// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The ordered inverse of A2 `migrate` (docs/25 §4.2).
//!
//! A migrated package is removed through one plan whose order is the contract:
//! stop the new unit and verify it quiesced, disable it and verify that, remove
//! the package files, write the previous unit back from the migration snapshot,
//! `daemon-reload`, restore the patched host QML and the legacy files, enable
//! and start the legacy unit only then, and finally restore the legacy receipt,
//! drop the marker and publish the registry and layout. The tests below assert
//! that order from a fake `systemctl`, and that every refusal writes nothing and
//! keeps the receipt, the snapshot and the marker.

use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::manifest::Bundle;
use scourge_core::migrate::{self, MigrationRequest};
use scourge_core::remove_migrated::{self, RemoveRequest};
use scourge_core::state::{Installed, Paths};
use scourge_core::transaction::{build_plan_with, Engine, Plan};
use scourge_core::util::{sha256_bytes, sha256_file};
use scourge_core::warnings::{self, Consent};
use serde_json::json;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

const LEGACY_ID: &str = "battery.legacy";
const PACKAGE: &str = "battery";
const UNIT: &str = "battery-daemon.service";
const LEGACY_DAEMON: &str = "/rw_data/battery/battery_daemon";
const LEGACY_UNIT: &str = "/etc/systemd/system/battery-daemon.service";
const LEGACY_DATA: &str = "/rw_data/battery";
const OWNER_DATA: &str = "/rw_data/battery/state/owner.json";
const RESTORE_SOURCE: &str = "/rw_data/battery/backup/latest/Advanced.qml";
const PACKAGE_DAEMON: &str = "/app/share/scourge/packages/battery/bin/battery_daemon";
const TILE_QML_PATH: &str =
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml";
const PAGE_QML_PATH: &str =
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml";
const ICON_PATH: &str =
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/assets/battery_icon_n.png";
const HOST_QML: &str = migrate::LEGACY_HOST_QML;
const PROBE_PORT: u16 = 46_998;

const PATCHED_QML: &[u8] = b"patched-advanced-qml\n";
const RESTORED_QML: &[u8] = b"restored-advanced-qml\n";
const LEGACY_DAEMON_BYTES: &[u8] = b"legacy-daemon";
const LEGACY_UNIT_BYTES: &[u8] = b"[Service]\nExecStart=/rw_data/battery/battery_daemon\n";
const NEW_UNIT_BYTES: &[u8] =
    b"[Service]\nExecStart=/app/share/scourge/packages/battery/bin/battery_daemon\n";
const NEW_DAEMON_BYTES: &[u8] = b"managed-daemon";
const TILE_QML: &[u8] = b"import QtQuick 2.0\nItem { signal activated() }\n";
const PAGE_QML: &[u8] = b"import QtQuick 2.0\nItem { property bool requested: false }\n";
const ICON_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The environment seams are process-wide, so the tests that set them run one
/// at a time. The guard restores what it found.
fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct TempRoot(PathBuf);

impl std::ops::Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unique(prefix: &str) -> TempRoot {
    static N: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "scourge-remove-migrated-{prefix}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&path).unwrap();
    TempRoot(path)
}

fn write_file(root: &Path, path: &str, data: &[u8], mode: u32) -> PathBuf {
    let host = root.join(path.trim_start_matches('/'));
    fs::create_dir_all(host.parent().unwrap()).unwrap();
    fs::write(&host, data).unwrap();
    fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap();
    host
}

fn gates() -> Gates {
    Gates {
        schema: 1,
        firmware: "TEST".into(),
        generated_by: "remove-migrated-test".into(),
        binary_order: Vec::new(),
        binaries: Vec::new(),
        smack_permissive: SmackGate {
            script: "/etc/smack_setup.sh".into(),
            flag: "/etc/smack_permissive".into(),
            flag_text: "flag\n".into(),
            stock_sha256: None,
            provisioned: true,
            replacements: Vec::new(),
        },
        limits: Limits {
            max_payload_file_bytes: 64 * 1024,
            max_total_backup_bytes: 4 * 1024 * 1024,
            free_space_margin_bytes: 0,
        },
    }
}

/// The bundle's default payload: the package daemon, the shared unit file, the
/// tile, the page and the icon.
const DEFAULT_PAYLOAD: &[(&str, &[u8])] = &[
    (PACKAGE_DAEMON, NEW_DAEMON_BYTES),
    (LEGACY_UNIT, NEW_UNIT_BYTES),
    (TILE_QML_PATH, TILE_QML),
    (PAGE_QML_PATH, PAGE_QML),
    (ICON_PATH, ICON_PNG),
];

/// A migrated `battery` install plus the seams a removal observes: the fake
/// `systemctl`, its log and its per-unit state live outside the fs root, so a
/// "no writes" assertion only sees machine state.
struct Fixture {
    root: TempRoot,
    seams: TempRoot,
    paths: Paths,
    host_qml: PathBuf,
    legacy_daemon: PathBuf,
    unit: PathBuf,
    owner_data: PathBuf,
    marker: PathBuf,
}

impl Fixture {
    fn new(prefix: &str) -> Fixture {
        let root = unique(prefix);
        let seams = unique(&format!("{prefix}-seams"));
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::write(
            paths.root.join("vehicle.json"),
            br#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();

        let legacy_daemon = write_file(&root, LEGACY_DAEMON, LEGACY_DAEMON_BYTES, 0o755);
        let unit = write_file(&root, LEGACY_UNIT, LEGACY_UNIT_BYTES, 0o644);
        let host_qml = write_file(&root, HOST_QML, PATCHED_QML, 0o644);
        write_file(&root, RESTORE_SOURCE, RESTORED_QML, 0o644);
        let owner_data = write_file(&root, OWNER_DATA, b"{\"owner\":true}\n", 0o640);
        Fixture {
            marker: root.join("rw_data/battery/.scourge-battery-package"),
            root,
            seams,
            paths,
            host_qml,
            legacy_daemon,
            unit,
            owner_data,
        }
    }

    fn host(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    fn catalog_path(&self) -> PathBuf {
        self.root.join("legacy_catalog.json")
    }

    fn bundle(&self) -> PathBuf {
        self.root.join("bundle")
    }

    /// Write the schema-2 catalog. `service_probe` carries the port the inverse
    /// re-verifies, so the receipt records it.
    fn write_catalog(&mut self) {
        self.write_catalog_with_daemon_mode(0o755);
    }

    /// The catalog with the daemon's captured mode. The legacy file on disk has
    /// to carry the same mode: `select_set` refuses a mode mismatch, so this is
    /// the only way to snapshot a mode other than 0755.
    fn write_catalog_with_daemon_mode(&mut self, mode: u32) {
        let document = json!({
            "schema": 2,
            "packages": [{
                "legacy_id": LEGACY_ID,
                "package": PACKAGE,
                "lineage": "scourge.legacy.battery",
                "display_name": "Battery (legacy installer)",
                "inventory_path": LEGACY_DATA,
                "service": UNIT,
                "service_probe": {"port": PROBE_PORT},
                "sets": [{
                    "set_id": "s2-b16a",
                    "set_source": format!("owner-asset:{}", "a".repeat(64)),
                    "capture_status": "captured",
                    "files": [{
                        "path": LEGACY_DAEMON,
                        "sha256": sha256_bytes(LEGACY_DAEMON_BYTES),
                        "size": LEGACY_DAEMON_BYTES.len(),
                        "mode": mode,
                    }],
                    "external_files": [{
                        "path": LEGACY_UNIT,
                        "sha256": sha256_bytes(LEGACY_UNIT_BYTES),
                        "size": LEGACY_UNIT_BYTES.len(),
                        "mode": 0o644,
                    }],
                    "owner_links": [],
                    "owner_data": [LEGACY_DATA],
                    "accounts": [],
                }],
                "host_variants": [{
                    "patched_sha256": sha256_file(&self.host_qml).unwrap(),
                    "restore_sha256": sha256_bytes(RESTORED_QML),
                    "restore_source": RESTORE_SOURCE,
                    "size": RESTORED_QML.len(),
                    "mode": 0o644,
                }],
                "restore_source": "/rw_data/battery/backup/latest",
                "migration": {},
                "provides": [],
            }],
        });
        fs::write(
            self.catalog_path(),
            serde_json::to_vec_pretty(&document).unwrap(),
        )
        .unwrap();
    }

    /// The catalog with no declared probe. A test that only needs the receipt
    /// and its snapshots does not have to race a fixed port against every other
    /// test binary the workspace runs in parallel.
    fn write_catalog_without_probe(&mut self) {
        self.write_catalog();
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(self.catalog_path()).unwrap()).unwrap();
        document["packages"][0]["service_probe"] = serde_json::Value::Null;
        fs::write(
            self.catalog_path(),
            serde_json::to_vec_pretty(&document).unwrap(),
        )
        .unwrap();
    }

    fn write_bundle(&self) {
        self.write_bundle_with(DEFAULT_PAYLOAD, &[UNIT], &[]);
    }

    /// The bundle with an explicit payload, unit list and optional `replaces`
    /// edges. `prior` is the live hash of the destination at bundle time (a
    /// package that overwrites a legacy file must declare it), or `absent` for
    /// a path the package creates.
    fn write_bundle_with(
        &self,
        files: &[(&str, &[u8])],
        services: &[&str],
        replaces: &[&str],
    ) {
        let bundle = self.bundle();
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (index, (destination, data)) in files.iter().enumerate() {
            let host = self.host(destination);
            let prior = if host.is_file() {
                json!({"kind": "sha256", "value": sha256_file(&host).unwrap()})
            } else {
                json!({"kind": "absent"})
            };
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
                "mode": if destination.ends_with(".service") { 420 } else { 493 },
                "prior": prior,
            }));
        }
        let service_specs: Vec<serde_json::Value> = services
            .iter()
            .map(|unit| json!({"unit": unit, "enable": true, "start": "require"}))
            .collect();
        let replace_specs: Vec<serde_json::Value> = replaces
            .iter()
            .map(|id| json!({"id": id, "range": ">=1.0.0"}))
            .collect();
        let manifest = json!({
            "schema": 2,
            "id": PACKAGE,
            "version": "1.0.0",
            "lineage": "scourge.battery",
            "display_name": "Battery",
            "description": "Battery care and charge estimate.",
            "class": "app",
            "scope": "package",
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.8.0",
            "protected": false,
            "removable": true,
            "requires_reboot": false,
            "ui": {
                "tiles": [{
                    "tile_id": "battery",
                    "order": 60,
                    "display_name": "Battery",
                    "tile_qml": TILE_QML_PATH,
                    "page_qml": PAGE_QML_PATH,
                    "icon": ICON_PATH,
                }],
                "contributions": [],
            },
            "relations": {
                "provides": [],
                "requires": [],
                "conflicts": [],
                "replaces": replace_specs,
            },
            "system_changes": [],
            "payload": payload,
            "files": specs,
            "permissions": {"micom": []},
            "services": service_specs,
            "data": [{"path": LEGACY_DATA, "purge_on_remove": false}],
            "adopt": [],
            "validation": {"level": "offline-only", "facets": ["manager plan/apply"]},
        });
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    /// The fake `systemctl`: every call is logged, the per-unit state is a file,
    /// and `start` refuses the legacy unit (its daemon is not a real binary) and
    /// records the hash of the unit file it was asked to start. That hash is how
    /// "no old start before the old unit is restored" is asserted.
    fn install_seams(&self) -> PathBuf {
        let state = self.seams.join("units");
        fs::create_dir_all(&state).unwrap();
        let log = self.seams.join("systemctl.log");
        let script = self.seams.join("fake-systemctl");
        let unit_file = self.unit.display().to_string();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 echo \"$@\" >> \"{log}\"\n\
                 cmd=$1\n\
                 shift\n\
                 unit=\"\"\n\
                 for a in \"$@\"; do\n\
                   case \"$a\" in --*) ;; *) unit=\"$a\" ;; esac\n\
                 done\n\
                 active=\"{state}/$unit.active\"\n\
                 enabled=\"{state}/$unit.enabled\"\n\
                 case \"$cmd\" in\n\
                   is-active) if [ -f \"$active\" ]; then exit 0; else exit 1; fi ;;\n\
                   is-enabled) if [ -f \"$enabled\" ]; then exit 0; else exit 1; fi ;;\n\
                   stop) if [ -f \"{ignore_stop}/$unit\" ]; then : ; else rm -f \"$active\"; fi ;;\n\
                   start) if [ -f \"{fail_start}\" ] && grep -qx \"$unit\" \"{fail_start}\" 2>/dev/null; then echo \"start-refused $unit\" >> \"{log}\"; exit 1; fi; \
                 if [ -f \"{fail_legacy}\" ] && grep -q \
                 'ExecStart=/rw_data/battery/battery_daemon' \"{unit_file}\" 2>/dev/null; then \
                 echo \"start-content failed\" >> \"{log}\"; exit 1; fi; \
                 echo \"start-content $(sha256sum \"{unit_file}\" 2>/dev/null | cut -d' ' -f1)\" >> \
                 \"{log}\"; touch \"$active\" ; \
                 if [ -f \"{state}/break-installed\" ]; then \
                 mkdir -p \"{installed}/unrelated.json/not-a-receipt\"; fi ;;\n\
                   restart) touch \"$active\" ;;\n\
                   enable) touch \"$enabled\" ;;\n\
                   disable) rm -f \"$enabled\" ;;\n\
                   *) ;;\n\
                 esac\n\
                 exit 0\n",
                log = log.display(),
                state = state.display(),
                unit_file = unit_file,
                fail_legacy = state.join("fail-legacy-start").display(),
                fail_start = state.join("fail-start").display(),
                ignore_stop = state.display(),
                installed = self.paths.installed().display(),
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("SCOURGE_SYSTEMCTL", &script);
        std::env::remove_var("SCOURGE_NO_SYSTEMD");
        script
    }

    fn set_unit_state(&self, active: bool, enabled: bool) {
        self.set_unit(UNIT, active, enabled);
    }

    fn set_unit(&self, unit: &str, active: bool, enabled: bool) {
        let state = self.seams.join("units");
        fs::create_dir_all(&state).unwrap();
        for (flag, want) in [("active", active), ("enabled", enabled)] {
            let path = state.join(format!("{unit}.{flag}"));
            if want {
                fs::write(&path, b"").unwrap();
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// Make the fake `systemctl` report success for `stop <unit>` while leaving
    /// the unit active, the way a wedged unit does.
    fn ignore_stop(&self, unit: &str) {
        let state = self.seams.join("units");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join(unit), b"").unwrap();
    }

    fn unit_active_for(&self, unit: &str) -> bool {
        self.seams
            .join("units")
            .join(format!("{unit}.active"))
            .exists()
    }

    /// Make the fake `systemctl` refuse to start the restored legacy unit, the
    /// way a real unit whose daemon is not executable would fail.
    fn fail_legacy_start(&self) {
        let state = self.seams.join("units");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("fail-legacy-start"), b"").unwrap();
    }

    /// Make the fake `systemctl` refuse `start <unit>` for one unit, the way a
    /// unit whose daemon is broken fails, while still enabling it.
    fn fail_start(&self, unit: &str) {
        let state = self.seams.join("units");
        fs::create_dir_all(&state).unwrap();
        let path = state.join("fail-start");
        let mut listed = fs::read_to_string(&path).unwrap_or_default();
        listed.push_str(unit);
        listed.push('\n');
        fs::write(&path, listed).unwrap();
    }

    /// Every systemctl line, trimmed and in order, for order assertions.
    fn log_lines(&self) -> Vec<String> {
        self.systemctl_log()
            .lines()
            .map(|line| line.trim().to_string())
            .collect()
    }

    fn unit_active(&self) -> bool {
        self.seams.join("units").join(format!("{UNIT}.active")).exists()
    }

    fn unit_enabled(&self) -> bool {
        self.seams
            .join("units")
            .join(format!("{UNIT}.enabled"))
            .exists()
    }

    fn systemctl_log(&self) -> String {
        fs::read_to_string(self.seams.join("systemctl.log")).unwrap_or_default()
    }

    fn reset_log(&self) {
        let _ = fs::remove_file(self.seams.join("systemctl.log"));
    }

    fn tree(root: &Path) -> Vec<String> {
        fn walk(root: &Path, current: &Path, out: &mut Vec<String>) {
            let Ok(entries) = fs::read_dir(current) else {
                return;
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
            paths.sort();
            for path in paths {
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .to_string();
                if meta.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(root, &path, out);
                } else if meta.file_type().is_symlink() {
                    out.push(format!("{rel}@{}", fs::read_link(&path).unwrap().display()));
                } else {
                    out.push(format!(
                        "{rel}:{}:{:o}",
                        sha256_file(&path).unwrap(),
                        meta.mode() & 0o7777
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out
    }

    /// The machine state a removal may touch; the manager's own state tree is
    /// excluded because a refused or rolled-back attempt legitimately journals
    /// there.
    fn machine_tree(&self) -> Vec<String> {
        Self::tree(&self.root)
            .into_iter()
            .filter(|line| !line.starts_with("rw_data/scourge/"))
            .collect()
    }

    fn migration_request(&self) -> MigrationRequest {
        MigrationRequest {
            legacy_id: LEGACY_ID.into(),
            bundle: self.bundle().to_string_lossy().to_string(),
            catalog: self.catalog_path().to_string_lossy().to_string(),
            catalog_sha256: sha256_bytes(&fs::read(self.catalog_path()).unwrap()),
            allow_unsigned: true,
            restore_source: None,
            restore_sha256: None,
            approve: true,
        }
    }

    /// Run the real migration so the inverse runs on a real receipt, snapshot
    /// and marker.
    fn migrate(&self) {
        self.migrate_raw();
        assert!(
            !self.legacy_daemon.exists(),
            "the migration retired no legacy daemon"
        );
    }

    /// The same migration without the retirement assertion: a bundle that also
    /// installs a file at the legacy daemon's path keeps it, and the inverse
    /// restores the legacy bytes over the package's.
    fn migrate_raw(&self) {
        self.set_unit_state(true, true);
        let request = self.migration_request();
        let plan = migrate::plan(&self.paths, &gates(), &request).expect("the fixture migrates");
        let consent = consent_for(&plan, true);
        migrate::apply(&self.paths, &gates(), &request, &consent).expect("the migration commits");
        assert!(self.marker.exists(), "the migration wrote no marker");
    }

    /// Adopt the legacy install first, the A1 shape a migration reuses.
    fn adopt(&self) -> Installed {
        // `adopt` reads the catalog from the manager's own state tree.
        fs::copy(self.catalog_path(), self.paths.legacy_catalog_path()).unwrap();
        self.set_unit_state(true, true);
        scourge_core::adopt::adopt(&self.paths, LEGACY_ID, true).expect("the adoption commits");
        Installed::load(&self.paths, PACKAGE)
            .unwrap()
            .expect("the adopted receipt is live")
    }

    fn remove_request(&self, allow_unsigned: bool) -> RemoveRequest {
        RemoveRequest {
            package: PACKAGE.into(),
            allow_unsigned,
            approve: true,
        }
    }

    fn remove_plan(&self) -> Plan {
        remove_migrated::plan(&self.paths, &gates(), &self.remove_request(true))
            .expect("the inverse plans")
    }

    fn remove(&self, plan: &Plan) -> scourge_core::Result<scourge_core::state::Receipt> {
        remove_migrated::apply(
            &self.paths,
            &gates(),
            &self.remove_request(true),
            &consent_for(plan, true),
        )
    }

    fn receipt(&self) -> Installed {
        Installed::load(&self.paths, PACKAGE)
            .unwrap()
            .expect("the migrated receipt is installed")
    }
}

/// The consent a caller gives: every hard warning by its stable code, with the
/// typed H1 confirmation.
fn consent_for(plan: &Plan, confirm_h1: bool) -> Consent {
    let mut consent = warnings::consent_for(
        &plan.warnings,
        &warnings::acceptance_values(&plan.warnings),
        confirm_h1,
    )
    .unwrap();
    consent.plan_id = plan.plan_id.clone();
    consent.consent_fp = plan.consent_fp.clone();
    consent
}

fn error_text(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

fn fresh(prefix: &str) -> (Fixture, MutexGuard<'static, ()>) {
    let guard = env_lock();
    let mut fixture = Fixture::new(prefix);
    fixture.write_catalog();
    fixture.write_bundle();
    fixture.install_seams();
    (fixture, guard)
}

#[test]
fn the_inverse_runs_in_the_asserted_order() {
    let (fixture, _guard) = fresh("order");
    fixture.migrate();
    let record = fixture.receipt().migration.clone().expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    assert!(snapshot.is_dir());
    fixture.reset_log();

    let receipt = fixture.remove(&fixture.remove_plan()).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");
    assert_eq!(receipt.action, "remove");

    // The whole service dialogue, in order: stop and prove it stopped, disable
    // and prove it is disabled, reload only after the unit file is back, and
    // enable/start the legacy unit last.
    let lines: Vec<String> = fixture
        .systemctl_log()
        .lines()
        .filter(|line| !line.starts_with("start-content"))
        .map(|line| line.trim().to_string())
        .collect();
    assert_eq!(
        lines,
        vec![
            // The transaction captures the state it must roll back to first.
            format!("is-enabled --quiet {UNIT}"),
            format!("is-active --quiet {UNIT}"),
            format!("stop {UNIT}"),
            format!("is-active --quiet {UNIT}"),
            format!("disable {UNIT}"),
            format!("is-enabled --quiet {UNIT}"),
            "daemon-reload".to_string(),
            format!("is-enabled --quiet {UNIT}"),
            format!("enable {UNIT}"),
            format!("is-enabled --quiet {UNIT}"),
            format!("is-active --quiet {UNIT}"),
            format!("start {UNIT}"),
            format!("is-active --quiet {UNIT}"),
        ],
        "the inverse ran out of order:\n{}",
        fixture.systemctl_log()
    );

    // The unit file the `start` was asked to start is the legacy unit, not the
    // package file: the legacy bytes were restored before the start.
    let started = fixture
        .systemctl_log()
        .lines()
        .find(|line| line.starts_with("start-content "))
        .expect("the fake logged the started unit content")
        .to_string();
    assert_eq!(
        started.trim(),
        format!("start-content {}", sha256_bytes(LEGACY_UNIT_BYTES)),
        "the legacy unit was started before it was restored"
    );

    // Steps 3 and 6: the package files are gone, the legacy files and the
    // patched host QML are back.
    assert!(!fixture.host(PACKAGE_DAEMON).exists());
    assert!(!fixture.host(TILE_QML_PATH).exists());
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    assert_eq!(fs::read(&fixture.host_qml).unwrap(), PATCHED_QML);
    assert_eq!(fs::read(&fixture.owner_data).unwrap(), b"{\"owner\":true}\n");

    // Step 8: the legacy receipt is live, the migrated one and the marker are
    // gone, and the snapshot the restored receipt names is kept.
    let legacy = Installed::load(&fixture.paths, LEGACY_ID)
        .unwrap()
        .expect("the legacy receipt is restored");
    assert_eq!(legacy.provenance, "legacy-adopted");
    assert_eq!(legacy.legacy_id, LEGACY_ID);
    assert_eq!(legacy.adoption_backup.as_deref(), Some(record.snapshot.as_str()));
    assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
    assert!(!fixture.marker.exists());
    assert!(snapshot.is_dir(), "the restored receipt's snapshot was pruned");
    for file in &legacy.files {
        let backup = file.backup.as_deref().expect("a file record");
        assert!(Path::new(backup).is_file(), "{backup}");
    }

    // The restored receipt is a normal adopted receipt again: removing it
    // restores the legacy bytes it snapshotted.
    Engine::new(&fixture.paths)
        .remove(LEGACY_ID)
        .expect("the restored legacy receipt is removable");
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
}

#[test]
fn a_dry_run_reports_the_migration_snapshot_and_consent_and_writes_nothing() {
    let (fixture, _guard) = fresh("dry-run");
    fixture.migrate();
    let record = fixture.receipt().migration.clone().unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let plan = remove_migrated::plan(
        &fixture.paths,
        &gates(),
        &RemoveRequest {
            package: PACKAGE.into(),
            allow_unsigned: true,
            approve: false,
        },
    )
    .expect("the dry run plans");
    let document = remove_migrated::view(&plan).unwrap();
    let value = serde_json::to_value(&document).unwrap();
    assert_eq!(value["status"], json!("planned"));
    assert_eq!(value["package"], json!(PACKAGE));
    assert_eq!(value["migration_id"], json!(PACKAGE));
    assert_eq!(value["legacy_id"], json!(LEGACY_ID));
    assert_eq!(value["snapshot"], json!(record.snapshot));
    assert_eq!(value["snapshot_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(value["consent_fp"].as_str().unwrap().len(), 64);
    assert_eq!(value["service"], json!(UNIT));
    assert_eq!(value["service_active"], json!(true));
    assert_eq!(value["service_enabled"], json!(true));
    assert_eq!(value["receipt"], json!(LEGACY_ID));
    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|warning| warning["code"].as_str())
        .collect();
    for code in [
        "remove.unsigned-bundle",
        "remove.migration-inverse",
        "remove.host-qml-restore",
        "remove.legacy-service-restore",
        "remove.receipt-restore",
        "remove.marker-remove",
    ] {
        assert!(codes.contains(&code), "{code} missing from {codes:?}");
    }
    // Every coded hard warning is accepted by its code, and the two H1 families
    // are among them.
    let h1: Vec<&str> = value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|warning| warning["h1"] == json!(true))
        .filter_map(|warning| warning["code"].as_str())
        .collect();
    for code in [
        "remove.unsigned-bundle",
        "remove.migration-inverse",
        "remove.host-qml-restore",
        "remove.legacy-service-restore",
    ] {
        assert!(h1.contains(&code), "{code} is not an H1: {h1:?}");
    }

    assert_eq!(fixture.machine_tree(), before, "the dry run wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "the dry run talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}

#[test]
fn stale_consent_and_a_missing_token_are_refused_with_no_writes() {
    let (fixture, _guard) = fresh("stale");
    fixture.migrate();
    let plan = fixture.remove_plan();
    let before = fixture.machine_tree();
    fixture.reset_log();

    // A fingerprint from a different plan is a stale plan.
    let mut stale = consent_for(&plan, true);
    stale.consent_fp = "c".repeat(64);
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &stale,
    )
    .expect_err("a stale fingerprint is refused");
    assert!(error_text(&error).contains("stale plan"), "{error:#}");

    // No token at all is the same refusal, not an unconsented run.
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &Consent::default(),
    )
    .expect_err("a missing consent token is refused");
    assert!(error_text(&error).contains("stale plan"), "{error:#}");

    // A hard warning the owner did not accept is refused by name.
    let mut partial = consent_for(&plan, true);
    partial.accepted_warnings.retain(|pair| pair.code != "remove.host-qml-restore");
    partial
        .accepted_warning_ids
        .retain(|id| !plan.warnings.iter().any(|warning| {
            warning.code == "remove.host-qml-restore" && &warning.id == id
        }));
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &partial,
    )
    .expect_err("a missing hard code is refused");
    assert!(
        error_text(&error).contains("must be accepted separately"),
        "{error:#}"
    );

    // An H1 without the typed confirmation is refused too.
    let unconfirmed = consent_for(&plan, false);
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &unconfirmed,
    )
    .expect_err("an unconfirmed H1 is refused");
    assert!(
        error_text(&error).contains("requires typed confirmation"),
        "{error:#}"
    );

    // A registry change between the plan and the run also expires consent.
    let other = fixture.remove_plan();
    fixture.paths.bump_registry_rev().unwrap();
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &consent_for(&other, true),
    )
    .expect_err("a changed registry is a stale plan");
    assert!(error_text(&error).contains("stale plan"), "{error:#}");

    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "a refusal talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}

#[test]
fn a_changed_host_qml_and_a_tampered_snapshot_are_refused_with_no_writes() {
    let (fixture, _guard) = fresh("tamper");
    fixture.migrate();
    let plan = fixture.remove_plan();
    fixture.reset_log();

    // The migration restored the unpatched variant; a host file rewritten after
    // that is not the file the inverse approved.
    let before = fixture.machine_tree();
    let original = fs::read(&fixture.host_qml).unwrap();
    fs::write(&fixture.host_qml, b"someone-edited-the-host-qml\n").unwrap();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a changed host file is refused");
    assert!(
        error_text(&error).contains("changed after the migration"),
        "{error:#}"
    );
    let error = remove_migrated::apply(
        &fixture.paths,
        &gates(),
        &fixture.remove_request(true),
        &consent_for(&plan, true),
    )
    .expect_err("a changed host file stops the commit");
    assert!(
        error_text(&error).contains("changed after the migration"),
        "{error:#}"
    );
    fs::write(&fixture.host_qml, &original).unwrap();
    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "a refusal talked to systemctl");

    // A rewritten snapshot copy is not a restore point.
    let record = fixture.receipt().migration.clone().unwrap();
    let snapshot = PathBuf::from(&record.snapshot);
    let copy = snapshot.join("host").read_dir().unwrap().next().unwrap().unwrap();
    let original = fs::read(copy.path()).unwrap();
    fs::write(copy.path(), b"tampered-host-qml\n").unwrap();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a tampered snapshot is refused");
    assert!(
        error_text(&error).contains("was modified") || error_text(&error).contains("rewritten"),
        "{error:#}"
    );
    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "a refusal talked to systemctl");
    fs::write(copy.path(), &original).unwrap();
    // With the copy restored the plan is valid again: the refusal was the
    // tamper, not a stale record.
    fixture.remove_plan();
}

#[test]
fn a_changed_service_state_is_refused_with_no_writes() {
    let (fixture, _guard) = fresh("service-state");
    fixture.migrate();

    // The snapshot records the state the migration captured; the receipt records
    // the same pair. A receipt edited to disagree is not a state the owner
    // approved, so the inverse stops instead of enabling or starting the unit on
    // a rewritten record.
    let mut receipt = fixture.receipt();
    for state in &mut receipt.replaced_service_states {
        if state.unit == UNIT {
            state.active = Some(false);
        }
    }
    receipt.save(&fixture.paths).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a rewritten service state is refused");
    assert!(
        error_text(&error).contains("the receipt records"),
        "{error:#}"
    );
    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "a refusal talked to systemctl");
    assert!(fixture.marker.exists());
}

#[test]
fn a_failed_restore_keeps_the_receipt_the_snapshot_and_the_marker() {
    let (fixture, _guard) = fresh("failure");
    fixture.migrate();
    let record = fixture.receipt().migration.clone().unwrap();
    let snapshot = PathBuf::from(&record.snapshot);
    let before = fixture.machine_tree();
    let receipt_before = fs::read(fixture.paths.installed_path(PACKAGE).unwrap()).unwrap();
    fixture.reset_log();

    // The fake `systemctl` refuses to start the restored legacy unit: its daemon
    // is not a real binary, and the rollback puts the package unit back so the
    // re-start of the new unit still succeeds.
    fixture.fail_legacy_start();
    let error = fixture
        .remove(&fixture.remove_plan())
        .expect_err("a failed legacy start rolls the inverse back");
    assert!(error_text(&error).contains(UNIT), "{error:#}");

    let after = fixture.receipt();
    assert_eq!(
        after.migration.as_ref(),
        Some(&record),
        "the migrated receipt was dropped"
    );
    assert_eq!(
        fs::read(fixture.paths.installed_path(PACKAGE).unwrap()).unwrap(),
        receipt_before,
        "the migrated receipt changed"
    );
    assert!(
        Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none(),
        "the legacy receipt was restored by a failed attempt"
    );
    assert!(snapshot.is_dir(), "the migration snapshot was pruned");
    assert!(fixture.marker.exists(), "the marker was removed");
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the rollback did not put the device back"
    );
    // The new unit is running again: the removal was withdrawn, not applied.
    assert!(fixture.unit_active());
    assert!(fixture.unit_enabled());
    // No pending transaction is left behind, so a retry is possible.
    assert!(
        scourge_core::transaction::pending_transaction(&fixture.paths)
            .unwrap()
            .is_none(),
        "a rolled-back removal left a pending transaction"
    );
}

#[test]
fn a_non_migrated_removal_still_uses_the_existing_path() {
    let guard = env_lock();
    let root = unique("plain");
    let paths = Paths::for_test(&root);
    paths.ensure_dirs().unwrap();
    fs::write(
        paths.root.join("vehicle.json"),
        br#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::remove_var("SCOURGE_SYSTEMCTL");

    // A minimal package with no migration, no service and no data directory.
    let bundle = root.join("bundle");
    fs::create_dir_all(bundle.join("payload")).unwrap();
    let data = b"plain-package\n";
    fs::write(bundle.join("payload/p0"), data).unwrap();
    let destination = "/app/share/scourge/packages/demo/f";
    let manifest = json!({
        "schema": 1,
        "id": "demo",
        "version": "0.1.0",
        "display_name": "Demo",
        "class": "app",
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "removable": true,
        "requires_reboot": false,
        "payload": [{"path": "p0", "sha256": sha256_bytes(data), "size": data.len()}],
        "files": [{
            "payload": "p0",
            "destination": destination,
            "sha256": sha256_bytes(data),
            "size": data.len(),
            "mode": 493,
            "prior": {"kind": "absent"},
        }],
    });
    fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let opened = Bundle::open(&bundle).unwrap();
    let plan = build_plan_with(&opened, &gates(), &paths, None, "unsigned", None).unwrap();
    let consent = consent_for(&plan, true);
    Engine::new(&paths)
        .apply_consented(&plan, &consent)
        .expect("the plain package installs");
    assert!(root.join("app/share/scourge/packages/demo/f").exists());

    // The inverse refuses a receipt that was not migrated: the generic path is
    // the only removal for it.
    let error = remove_migrated::plan(&paths, &gates(), &RemoveRequest::for_package("demo"))
        .expect_err("a plain package has no inverse");
    assert!(
        error_text(&error).contains("was not installed by `migrate`"),
        "{error:#}"
    );
    let removed = Engine::new(&paths).remove("demo").expect("the plain removal commits");
    assert_eq!(removed.status, "ok");
    assert_eq!(removed.action, "remove");
    assert!(!root.join("app/share/scourge/packages/demo/f").exists());
    assert!(Installed::load(&paths, "demo").unwrap().is_none());
    drop(guard);
}

#[test]
fn unsigned_trust_needs_allow_unsigned_and_the_dispatch_names_the_inverse() {
    let (fixture, _guard) = fresh("unsigned");
    fixture.migrate();
    assert_eq!(fixture.receipt().trust, "unsigned");

    // The recorded trust decision is `unsigned`, so the owner has to say so.
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(false))
        .expect_err("an unsigned receipt needs --allow-unsigned");
    assert!(error_text(&error).contains("--allow-unsigned"), "{error:#}");

    // `Engine::remove` dispatches to the inverse and stops for the missing
    // consent token: nothing is written and the message names both the path and
    // the flag.
    let before = fixture.machine_tree();
    fixture.reset_log();
    let error = Engine::new(&fixture.paths)
        .remove(PACKAGE)
        .expect_err("the no-consent entry point refuses a migrated receipt");
    let text = error_text(&error);
    assert!(text.contains("remove_migrated"), "{text}");
    assert!(text.contains("--allow-unsigned"), "{text}");
    assert_eq!(fixture.machine_tree(), before, "the dispatch wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "the dispatch talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}

#[test]
fn the_plan_covers_the_snapshot_service_and_receipt() {
    let (fixture, _guard) = fresh("plan");
    fixture.migrate();
    let record = fixture.receipt().migration.clone().unwrap();
    let plan = fixture.remove_plan();
    let inverse = plan.remove_migration.as_ref().expect("the inverse facts");
    assert_eq!(inverse.package, PACKAGE);
    assert_eq!(inverse.legacy_id, LEGACY_ID);
    assert_eq!(inverse.set_id, record.set_id);
    assert_eq!(inverse.snapshot, record.snapshot);
    assert_eq!(inverse.receipt, LEGACY_ID);
    assert_eq!(inverse.marker, format!("/rw_data/{PACKAGE}/.scourge-{PACKAGE}-package"));
    assert_eq!(inverse.service, UNIT);
    assert_eq!(inverse.probe_port, Some(PROBE_PORT));
    // The shared unit file is restored in step 4, not removed in step 3.
    let unit = inverse.unit.as_ref().expect("the unit restore");
    assert_eq!(unit.path, LEGACY_UNIT);
    assert_eq!(unit.sha256, sha256_bytes(LEGACY_UNIT_BYTES));
    assert!(!inverse
        .retire
        .iter()
        .any(|file| file.path == LEGACY_UNIT));
    // Owner data is never retired.
    assert!(!inverse.retire.iter().any(|file| file.path == OWNER_DATA));
    // The patched host QML is restored from the snapshot.
    assert!(inverse
        .restore
        .iter()
        .any(|entry| entry.path == HOST_QML && entry.sha256 == sha256_bytes(PATCHED_QML)));
    assert!(inverse
        .restore
        .iter()
        .any(|entry| entry.path == LEGACY_DAEMON));

    // The order inside the plan is the order the executor asserts: removals,
    // then the unit, then the legacy files.
    let descriptions: Vec<&str> = plan
        .mutations
        .iter()
        .map(|mutation| mutation.description.as_str())
        .collect();
    let unit_at = descriptions
        .iter()
        .position(|text| text.starts_with(remove_migrated::STEP_RESTORE_UNIT))
        .expect("the unit mutation");
    assert!(descriptions[..unit_at]
        .iter()
        .all(|text| text.starts_with(remove_migrated::STEP_REMOVE_FILE)));
    assert!(descriptions[unit_at + 1..]
        .iter()
        .all(|text| text.starts_with(remove_migrated::STEP_RESTORE_FILE)));

    // The snapshot digest and the inverse facts are inside the consent: a
    // rewritten snapshot is a different fingerprint.
    assert_eq!(inverse.snapshot_sha256.len(), 64);
    let mut tampered = plan.clone();
    tampered
        .remove_migration
        .as_mut()
        .unwrap()
        .snapshot_sha256 = "d".repeat(64);
    tampered.reseal(&fixture.paths).unwrap();
    assert_ne!(tampered.consent_fp, plan.consent_fp);
}

// ---------------------------------------------------------------------------
// Review findings
// ---------------------------------------------------------------------------

const TWEAKS: &str = "tweaks";
const TWEAKS_FILE: &str = "/app/share/scourge/packages/tweaks/tweaks.conf";
const TWEAKS_UNIT: &str = "tweaks.service";
const TWEAKS_UNIT_PATH: &str = "/etc/systemd/system/tweaks.service";
/// The layer `tweaks` was installed over. A replacement restores it from the
/// replaced receipt's backup, and the inverse leaves it in place.
const TWEAKS_PRIOR: &[u8] = b"pre-tweaks-layer\n";
const TWEAKS_CONF: &[u8] = b"tweaks-config\n";
const TWEAKS_SERVICE: &[u8] = b"[Service]\nExecStart=/app/share/scourge/packages/tweaks/tweaks\n";
/// A path inside the package namespace, which the package owns and the legacy
/// install shipped bytes at: a snapshot-shared path that is not the legacy unit.
const SHARED_LEGACY_FILE: &str = "/app/share/scourge/packages/battery/share/legacy.dat";
const LEGACY_SHARED_BYTES: &[u8] = b"legacy-shared-file\n";
const NEW_SHARED_BYTES: &[u8] = b"managed-shared-file\n";
const MANAGED_UNIT: &str = "battery-managed.service";
const MANAGED_UNIT_PATH: &str = "/etc/systemd/system/battery-managed.service";
const MANAGED_UNIT_BYTES: &[u8] = b"[Service]\nExecStart=/app/share/scourge/packages/battery/bin/managed\n";

impl Fixture {
    /// Install a second package over a prior layer, with its own unit. A
    /// migration bundle can then declare `replaces` for it.
    fn install_tweaks(&self) {
        // The layer tweaks is installed over: the replacement restores it from
        // tweaks' own backup.
        write_file(&self.root, TWEAKS_FILE, TWEAKS_PRIOR, 0o755);
        let bundle = self.root.join("bundle-tweaks");
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let files: [(&str, &[u8], serde_json::Value, u32); 2] = [
            (
                TWEAKS_FILE,
                TWEAKS_CONF,
                json!({"kind": "sha256", "value": sha256_bytes(TWEAKS_PRIOR)}),
                493,
            ),
            (TWEAKS_UNIT_PATH, TWEAKS_SERVICE, json!({"kind": "absent"}), 420),
        ];
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (index, (destination, data, prior, mode)) in files.iter().enumerate() {
            let name = format!("t{index}");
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
                "mode": mode,
                "prior": prior,
            }));
        }
        let manifest = json!({
            "schema": 2,
            "id": TWEAKS,
            "version": "1.4.0",
            "lineage": "scourge.tweaks",
            "display_name": "Tweaks",
            "description": "Second package the migration replaces.",
            "class": "app",
            "scope": "package",
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.8.0",
            "protected": false,
            "removable": true,
            "requires_reboot": false,
            "relations": {"provides": [], "requires": [], "conflicts": [], "replaces": []},
            "system_changes": [],
            "payload": payload,
            "files": specs,
            "permissions": {"micom": []},
            "services": [{"unit": TWEAKS_UNIT, "enable": true, "start": "require"}],
            "validation": {"level": "offline-only", "facets": ["manager plan/apply"]},
        });
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let opened = Bundle::open(&bundle).expect("the tweaks bundle opens");
        let plan = build_plan_with(&opened, &gates(), &self.paths, None, "unsigned", None)
            .expect("tweaks plans");
        let consent = consent_for(&plan, true);
        Engine::new(&self.paths)
            .apply_consented(&plan, &consent)
            .expect("tweaks installs");
        assert_eq!(fs::read(self.host(TWEAKS_FILE)).unwrap(), TWEAKS_CONF);
        assert!(self.unit_active_for(TWEAKS_UNIT), "tweaks did not start");
    }

}

fn smack_writable(probe: &Path) -> bool {
    set_smack(probe, "scourge-probe").is_ok()
}

/// The snapshot's copy for one restored path, read from `snapshot.json`.
fn snapshot_copy(snapshot: &Path, path: &str) -> PathBuf {
    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(snapshot.join("snapshot.json")).unwrap()).unwrap();
    let entry = document["managed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["source"] == path)
        .unwrap_or_else(|| panic!("the snapshot describes no copy for {path}"));
    snapshot.join(entry["copy"].as_str().unwrap())
}

fn clear_smack(path: &Path) {
    use std::ffi::CString;
    let file = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = CString::new("security.SMACK64").unwrap();
    unsafe {
        libc::removexattr(file.as_ptr(), name.as_ptr());
    }
}

fn set_smack(path: &Path, label: &str) -> std::io::Result<()> {
    use std::ffi::CString;
    let file = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = CString::new("security.SMACK64").unwrap();
    let value = CString::new(label).unwrap();
    let rc = unsafe {
        libc::setxattr(
            file.as_ptr(),
            name.as_ptr(),
            value.as_ptr() as *const libc::c_void,
            label.len(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn smack_of(path: &Path) -> Option<String> {
    use std::ffi::CString;
    let file = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = CString::new("security.SMACK64").unwrap();
    let mut buffer = vec![0u8; 256];
    let rc = unsafe {
        libc::getxattr(
            file.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr() as *mut libc::c_void,
            buffer.len(),
        )
    };
    if rc < 0 {
        return None;
    }
    buffer.truncate(rc as usize);
    String::from_utf8(buffer).ok()
}

/// Finding 1: a migration that reuses an A1 adoption keeps the adoption's own
/// snapshot, which is a different directory from the migration snapshot. The
/// inverse verifies the retained receipt on its own (a present directory whose
/// file backups are inside it and readable) instead of demanding that the two
/// snapshots be equal, so an adopted-then-migrated package is removable and
/// both snapshots end up with exactly one job.
#[test]
fn an_adopted_then_migrated_package_is_removable_and_keeps_its_own_snapshot() {
    let (fixture, _guard) = fresh("adopted");
    let adopted = fixture.adopt();
    assert_eq!(adopted.provenance, "legacy-adopted");
    assert_eq!(adopted.legacy_id, LEGACY_ID);
    assert_eq!(adopted.id, PACKAGE);
    let adoption_snapshot = PathBuf::from(
        adopted
            .adoption_backup
            .clone()
            .expect("the adoption names a snapshot"),
    );
    assert!(adoption_snapshot.is_dir());

    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let migration_snapshot = PathBuf::from(&record.snapshot);
    assert_ne!(
        migration_snapshot, adoption_snapshot,
        "the migration must keep the adoption's own snapshot instead of replacing it"
    );

    let plan = fixture.remove_plan();
    let inverse = plan.remove_migration.clone().expect("the inverse facts");
    // A retained adoption keeps the package id as its receipt id.
    assert_eq!(inverse.receipt, PACKAGE);
    assert_eq!(inverse.receipts.len(), 1);
    assert_eq!(inverse.receipts[0].id, PACKAGE);
    assert_eq!(
        inverse.receipts[0].adoption_backup.as_deref(),
        Some(adoption_snapshot.to_string_lossy().as_ref())
    );

    let receipt = fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");

    // The adoption receipt is live again, at its own id, naming its own
    // snapshot: the migration's snapshot was never its restore point.
    let restored = Installed::load(&fixture.paths, PACKAGE)
        .unwrap()
        .expect("the adoption receipt is restored");
    assert_eq!(restored.provenance, "legacy-adopted");
    assert_eq!(restored.migration, None);
    assert_eq!(
        restored.adoption_backup.as_deref(),
        Some(adoption_snapshot.to_string_lossy().as_ref())
    );
    assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());
    assert!(adoption_snapshot.is_dir(), "the adoption snapshot was pruned");
    for file in &restored.files {
        let backup = file.backup.as_deref().expect("an adoption file record");
        assert!(Path::new(backup).is_file(), "{backup}");
    }

    // The legacy bytes came back from the migration snapshot, and the marker is
    // gone with the migration record.
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    assert!(!fixture.marker.exists());

    // A later generic removal of the restored adoption still restores bytes
    // from the adoption's snapshot.
    Engine::for_test(&fixture.paths)
        .remove(PACKAGE)
        .expect("the restored adoption is removable");
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
}

/// Sol gate: a migration that would also replace another installed package
/// is refused at plan time. The A2 inverse restores only the migration's own
/// legacy adoption, so the forward operation may not create an installation
/// remove cannot invert.
#[test]
fn a_migration_that_replaces_a_second_package_is_refused_at_plan() {
    let (fixture, _guard) = fresh("replaces");
    fixture.install_tweaks();
    // The battery bundle now also replaces `tweaks`.
    fixture.write_bundle_with(DEFAULT_PAYLOAD, &[UNIT], &[TWEAKS]);
    let before = fixture.machine_tree();
    let request = fixture.migration_request();
    let error = migrate::plan(&fixture.paths, &gates(), &request)
        .expect_err("the forward migration refuses a second replaced package");
    let text = error_text(&error);
    assert!(text.contains("migration-additional-replaces"), "{text}");
    assert!(text.contains(TWEAKS), "{text}");
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refused plan wrote to the device"
    );
    assert!(!fixture.marker.exists(), "the refused plan wrote a marker");
    assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
    assert!(
        Installed::load(&fixture.paths, TWEAKS).unwrap().is_some(),
        "the refused plan removed the other package"
    );
}

/// Defence in depth: a receipt written by an older manager may already carry
/// a second replaced package. The forward gate cannot help that state, so the
/// inverse still refuses before a plan exists.
#[test]
fn an_old_receipt_with_a_second_replaced_package_is_refused_by_the_inverse() {
    let (fixture, _guard) = fresh("old-receipt");
    fixture.install_tweaks();
    fixture.migrate();
    let mut installed = fixture.receipt();
    let tweaks = Installed::load(&fixture.paths, TWEAKS)
        .unwrap()
        .expect("the tweaks receipt is installed");
    let backups: Vec<PathBuf> = tweaks
        .files
        .iter()
        .filter_map(|file| file.backup.as_ref().map(PathBuf::from))
        .collect();
    installed.replaced_receipts.push(tweaks);
    installed.save(&fixture.paths).unwrap();
    let before = fixture.machine_tree();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("the inverse refuses an old receipt with a second replaced package");
    let text = error_text(&error);
    assert!(text.contains("not implemented"), "{text}");
    assert!(text.contains(TWEAKS), "{text}");
    assert!(text.contains("stays installed"), "{text}");
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the inverse refusal wrote to the device"
    );
    for backup in backups {
        assert!(backup.is_file(), "{} was pruned", backup.display());
    }
    let installed = fixture.receipt();
    assert!(installed.migration.is_some());
    assert_eq!(installed.replaced_receipts.len(), 2);
}

/// Finding 3: `verify_snapshot` only proves the entries it finds, so an entry
/// deleted from `snapshot.json` would pass and the inverse would commit with a
/// legacy file missing. The document is cross-checked against the retained
/// receipt and the migration record, and a missing entry fails closed.
#[test]
fn a_snapshot_document_missing_a_legacy_file_is_refused_with_no_writes() {
    let (fixture, _guard) = fresh("missing-entry");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let document_path = PathBuf::from(&record.snapshot).join("snapshot.json");
    let original = fs::read(&document_path).unwrap();
    let mut document: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let entries = document["managed"].as_array_mut().unwrap();
    assert_eq!(entries.len(), 2, "{document}");
    let removed = entries.remove(0);
    fs::write(&document_path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();

    let before = fixture.machine_tree();
    fixture.reset_log();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a snapshot missing a legacy file is refused");
    let text = error_text(&error);
    assert!(
        text.contains("does not describe legacy file"),
        "{text}\nremoved {}",
        removed["source"]
    );
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a rewritten snapshot is a stale plan, not a plain error: {text}"
    );
    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    assert_eq!(fixture.systemctl_log(), "", "a refusal talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());

    // An extra entry is the same class of rewrite and is refused too. The
    // document is intact again first, so the extra entry is the only change.
    let mut document: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let extra_copy = PathBuf::from(&record.snapshot).join("files/000-unrecorded");
    fs::write(&extra_copy, b"unrecorded\n").unwrap();
    fs::set_permissions(&extra_copy, fs::Permissions::from_mode(0o644)).unwrap();
    document["managed"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "source": "/rw_data/battery/unrecorded",
            "copy": extra_copy.to_string_lossy(),
            "sha256": sha256_bytes(b"unrecorded\n"),
            "size": b"unrecorded\n".len(),
            "mode": 0o644,
        }));
    fs::write(&document_path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("an extra snapshot entry is refused");
    assert!(
        error_text(&error).contains("does not record"),
        "{error:#}"
    );
    fs::write(&document_path, &original).unwrap();
    assert_eq!(fixture.machine_tree(), before, "a refusal wrote to the device");
    // With the document restored the plan is valid again: the refusal was the
    // rewrite, not a stale record.
    fixture.remove_plan();
}

/// Finding 4: a path both installs own may still hold the package's bytes when
/// the inverse runs — the migration replaced the legacy file by writing the
/// package file at the same path. Every snapshot-shared path is restored from
/// the snapshot, not just the unit, and a live file that is neither the
/// package's bytes nor the recorded prior is still a stale plan.
///
/// The catalogue gates only let a legacy install own its own unit outside the
/// inventory, so a second shared path is built here by recording one in the
/// migration snapshot and the retained receipt. The inverse must not depend on
/// the gates never widening.
#[test]
fn a_shared_non_unit_path_is_restored_from_the_snapshot() {
    let (fixture, _guard) = fresh("shared");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    // The package owns this path and wrote its own bytes there.
    write_file(&fixture.root, SHARED_LEGACY_FILE, NEW_SHARED_BYTES, 0o644);
    let package_hash = sha256_bytes(NEW_SHARED_BYTES);
    let legacy_hash = sha256_bytes(LEGACY_SHARED_BYTES);
    // The pre-migration bytes, snapshot and receipt record alike.
    let copy = snapshot.join("files/900-shared");
    fs::write(&copy, LEGACY_SHARED_BYTES).unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o644)).unwrap();
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(snapshot.join("snapshot.json")).unwrap()).unwrap();
    document["managed"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "source": SHARED_LEGACY_FILE,
            "copy": copy.to_string_lossy(),
            "sha256": legacy_hash,
            "size": LEGACY_SHARED_BYTES.len(),
            "mode": 0o644,
        }));
    fs::write(
        snapshot.join("snapshot.json"),
        serde_json::to_vec_pretty(&document).unwrap(),
    )
    .unwrap();

    let mut installed = fixture.receipt();
    installed.files.push(scourge_core::state::FileRecord {
        destination: SHARED_LEGACY_FILE.into(),
        sha256: package_hash,
        operation: "write".into(),
        prior_sha256: Some(legacy_hash.clone()),
        backup: None,
    });
    let retained = installed
        .replaced_receipts
        .iter_mut()
        .find(|receipt| receipt.legacy_id == LEGACY_ID)
        .expect("the retained legacy receipt");
    retained.files.push(scourge_core::state::FileRecord {
        destination: SHARED_LEGACY_FILE.into(),
        sha256: legacy_hash.clone(),
        operation: "adopt".into(),
        prior_sha256: Some(legacy_hash),
        backup: Some(copy.to_string_lossy().to_string()),
    });
    installed.save(&fixture.paths).unwrap();

    // The live file is neither the package's bytes nor the recorded prior:
    // that is not a shared path any more, and it fails closed as a stale plan.
    let current = fs::read(fixture.host(SHARED_LEGACY_FILE)).unwrap();
    fs::write(fixture.host(SHARED_LEGACY_FILE), b"somebody-else\n").unwrap();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a rewritten shared path is refused");
    let text = error_text(&error);
    assert!(text.contains(SHARED_LEGACY_FILE), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a changed live file is a stale plan: {text}"
    );
    fs::write(fixture.host(SHARED_LEGACY_FILE), &current).unwrap();

    // Holding the package's own bytes is accepted: the path is restored from
    // the snapshot instead of being rejected as drift.
    let plan = fixture.remove_plan();
    let inverse = plan.remove_migration.clone().expect("the inverse facts");
    assert_eq!(
        inverse.unit.as_ref().map(|entry| entry.path.as_str()),
        Some(LEGACY_UNIT),
        "the shared file must not be mistaken for the legacy unit"
    );
    assert!(
        !inverse
            .retire
            .iter()
            .any(|file| file.path == SHARED_LEGACY_FILE),
        "the shared path was planned for removal"
    );
    assert!(
        inverse.restore.iter().any(|entry| {
            entry.path == SHARED_LEGACY_FILE && entry.sha256 == sha256_bytes(LEGACY_SHARED_BYTES)
        }),
        "the shared path is not restored from the snapshot"
    );
    let receipt = fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");

    // Both installs' bytes are back where the snapshot recorded them: the
    // legacy pre-migration bytes at the shared path, and the legacy unit.
    assert_eq!(
        fs::read(fixture.host(SHARED_LEGACY_FILE)).unwrap(),
        LEGACY_SHARED_BYTES
    );
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
    assert!(!fixture.marker.exists());
    let legacy = Installed::load(&fixture.paths, LEGACY_ID)
        .unwrap()
        .expect("the legacy receipt is restored");
    assert!(legacy
        .files
        .iter()
        .any(|file| file.destination == SHARED_LEGACY_FILE));
}

/// Finding 5: the marker is removed inside the transaction, before the commit
/// record. A failure after that point must put it back, so the migrated receipt
/// and its marker never disagree. The commit record write is forced to fail by
/// putting a directory where the receipt's `last.json` belongs.
#[test]
fn a_failed_commit_keeps_the_marker_and_a_coherent_receipt() {
    let (fixture, _guard) = fresh("marker-rollback");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    let plan = fixture.remove_plan();
    let marker_before = fs::read(&fixture.marker).unwrap();

    let last = fixture.paths.receipts().join("last.json");
    let _ = fs::remove_file(&last);
    fs::create_dir_all(last.join("occupied")).unwrap();

    let error = fixture
        .remove(&plan)
        .expect_err("the commit record cannot be written");
    assert!(
        error_text(&error).contains("last.json"),
        "unexpected refusal: {error:#}"
    );
    // The transaction is still pending: the removal never committed, so
    // recovery owns it.
    assert!(
        scourge_core::transaction::pending_transaction(&fixture.paths)
            .unwrap()
            .is_some(),
        "a failed commit left no transaction to recover"
    );
    // The marker was never removed: step 8's marker comes after the commit
    // record, so the migrated receipt and its marker are still together.
    assert!(
        fixture.marker.exists(),
        "the marker was removed before the commit: {error:#}"
    );
    assert_eq!(fs::read(&fixture.marker).unwrap(), marker_before);

    // The receipt document was written before the failing second copy, so this
    // transaction is committed: recovery finishes it, and finishing includes
    // the marker removal the forward path never reached.
    Engine::new(&fixture.paths)
        .recover()
        .expect("recovery finishes the committed removal");
    assert!(
        !fixture.marker.exists(),
        "recovery left the marker of a committed removal behind"
    );
    assert!(Installed::load(&fixture.paths, PACKAGE).unwrap().is_none());
    let legacy = Installed::load(&fixture.paths, LEGACY_ID)
        .unwrap()
        .expect("the legacy receipt is live after recovery");
    assert_eq!(legacy.provenance, "legacy-adopted");
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    assert_eq!(fs::read(&fixture.legacy_daemon).unwrap(), LEGACY_DAEMON_BYTES);
    assert!(snapshot.is_dir(), "the restored receipt's snapshot was pruned");
    assert!(
        scourge_core::transaction::pending_transaction(&fixture.paths)
            .unwrap()
            .is_none(),
        "recovery left a pending transaction"
    );
}

/// Finding 5, the crash window: the marker is removed only after the commit
/// record, so a crash between the two leaves the migrated receipt and its
/// marker together and the recovery rollback restores both. Runs in a child
/// process because the failpoint aborts it:
/// `cargo test -p scourge-core --features test-hooks --test remove_migrated`.
#[cfg(all(feature = "test-hooks", debug_assertions))]
#[test]
fn a_crash_before_the_commit_record_keeps_the_marker_and_the_receipt() {
    use std::process::Command;

    const CHILD_ENV: &str = "SCOURGE_REMOVE_MIGRATED_CRASH_CHILD";
    const ROOT_ENV: &str = "SCOURGE_REMOVE_MIGRATED_CRASH_ROOT";
    const CRASH_MARKER: &str = "SCOURGE-TEST-CRASH";

    // The child re-executes this binary's driver test below.
    if std::env::var_os(CHILD_ENV).is_some() {
        return;
    }
    let (fixture, _guard) = fresh("marker-crash");
    fixture.migrate();
    let marker_before = fs::read(&fixture.marker).unwrap();

    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "crash_child_removes_the_migrated_package",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .env(ROOT_ENV, fixture.root.to_string_lossy().to_string())
        .env("SCOURGE_TEST_CRASH_AT", "pre-receipt")
        .output()
        .expect("the crash child runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains(CRASH_MARKER),
        "the child did not crash at the failpoint:\n{text}"
    );

    // The marker was never removed, so the migrated receipt is still whole.
    assert!(
        fixture.marker.exists(),
        "the crash removed the marker before the commit"
    );
    assert_eq!(fs::read(&fixture.marker).unwrap(), marker_before);
    // The forward path has already dropped the migrated receipt file; the
    // rollback source is the transaction's own state-before, which still names
    // the receipt (and therefore the marker) the crash must put back.
    let pending = scourge_core::transaction::pending_transaction(&fixture.paths)
        .unwrap()
        .expect("the crash left a pending transaction");
    let saved = fs::read(Path::new(&pending).join(format!("state-before/installed/{PACKAGE}.json")))
        .expect("state-before no longer holds the migrated receipt");
    assert!(
        String::from_utf8_lossy(&saved).contains("migration"),
        "the rollback source lost the migration record"
    );

    Engine::new(&fixture.paths)
        .recover()
        .expect("recovery rolls the crashed removal back");
    assert!(
        fixture.marker.exists(),
        "recovery dropped the marker of the receipt it restored"
    );
    assert_eq!(fs::read(&fixture.marker).unwrap(), marker_before);
    assert!(fixture.receipt().migration.is_some());
    assert!(Installed::load(&fixture.paths, LEGACY_ID).unwrap().is_none());
    assert_eq!(fs::read(&fixture.unit).unwrap(), NEW_UNIT_BYTES);
}

/// The child the crash test above re-executes: plan and run the inverse against
/// the fixture root it is handed. `SCOURGE_TEST_CRASH_AT` aborts it inside the
/// transaction, and the parent never reaches the assertion below.
#[cfg(all(feature = "test-hooks", debug_assertions))]
#[test]
fn crash_child_removes_the_migrated_package() {
    if std::env::var_os("SCOURGE_REMOVE_MIGRATED_CRASH_CHILD").is_none() {
        return;
    }
    let root = std::env::var("SCOURGE_REMOVE_MIGRATED_CRASH_ROOT").unwrap();
    let paths = Paths::for_test(Path::new(&root));
    let plan = remove_migrated::plan(&paths, &gates(), &remove_request_for(true))
        .expect("the child plans the inverse");
    let consent = consent_for(&plan, true);
    let request = remove_request_for(true);
    let _ = remove_migrated::apply(&paths, &gates(), &request, &consent);
    panic!("the failpoint did not abort the inverse");
}

#[cfg(all(feature = "test-hooks", debug_assertions))]
fn remove_request_for(approve: bool) -> RemoveRequest {
    RemoveRequest {
        package: PACKAGE.into(),
        allow_unsigned: true,
        approve,
    }
}

/// Finding 6: `stop` reporting success is not proof. A distinct new unit that
/// stays active must stop the inverse before the first file is removed, or the
/// removal deletes files under a live writer.
#[test]
fn a_new_unit_that_stays_active_stops_the_inverse() {
    let (fixture, _guard) = fresh("stuck-unit");
    // A distinct new unit: the package's own name, not the legacy unit's, so
    // the bundle never writes the legacy unit file.
    let payload: &[(&str, &[u8])] = &[
        (PACKAGE_DAEMON, NEW_DAEMON_BYTES),
        (MANAGED_UNIT_PATH, MANAGED_UNIT_BYTES),
        (TILE_QML_PATH, TILE_QML),
        (PAGE_QML_PATH, PAGE_QML),
        (ICON_PATH, ICON_PNG),
    ];
    fixture.write_bundle_with(payload, &[MANAGED_UNIT], &[]);
    fixture.migrate();
    assert!(
        fixture.unit_active_for(MANAGED_UNIT),
        "the new unit did not start"
    );
    assert!(!fixture.unit_active(), "the legacy unit is still active");
    // `stop` now reports success and leaves the unit running.
    fixture.ignore_stop(MANAGED_UNIT);
    let plan = fixture.remove_plan();
    assert_eq!(
        plan.services
            .iter()
            .map(|spec| spec.unit.as_str())
            .collect::<Vec<&str>>(),
        vec![MANAGED_UNIT]
    );

    let before = fixture.machine_tree();
    fixture.reset_log();
    let error = fixture
        .remove(&plan)
        .expect_err("a live new unit stops the inverse");
    assert!(
        error_text(&error).contains(MANAGED_UNIT),
        "the refusal does not name the live unit: {error:#}"
    );
    assert_eq!(fixture.machine_tree(), before, "the refusal wrote to the device");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
    assert!(
        fs::read(fixture.host(PACKAGE_DAEMON)).is_ok(),
        "a package file was removed under a live unit"
    );
    let log = fixture.systemctl_log();
    let lines: Vec<&str> = log.lines().map(str::trim).collect();
    let stopped = lines
        .iter()
        .position(|line| *line == format!("stop {MANAGED_UNIT}"))
        .unwrap_or_else(|| panic!("no stop attempt in:\n{log}"));
    assert_eq!(
        lines.get(stopped + 1).copied(),
        Some(format!("is-active --quiet {MANAGED_UNIT}").as_str()),
        "the stop was not verified:\n{log}"
    );
}

/// Finding 7: the restored bytes take their mode, owner and SMACK labels from
/// the snapshot entry, before `daemon-reload` and before the legacy unit starts.
/// A file the package's bytes replaced and a file whose bytes are already the
/// legacy ones are both covered.
#[test]
fn the_restored_legacy_metadata_comes_from_the_snapshot_entry() {
    // Held for the whole test: `install_seams` sets a process-wide variable and
    // the fake `systemctl` stays in the environment until the guard drops.
    let _guard = env_lock();
    let mut fixture = Fixture::new("metadata");
    fixture.write_bundle();
    // A mode that only the snapshot records: the catalog has to agree with the
    // legacy file, so both move off 0755 together.
    fs::set_permissions(&fixture.legacy_daemon, fs::Permissions::from_mode(0o750)).unwrap();
    fixture.write_catalog_with_daemon_mode(0o750);
    fixture.install_seams();
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    let daemon_copy = fs::read_dir(snapshot.join("files"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().contains("battery_daemon"))
        .expect("the daemon's snapshot copy");

    // The bytes are already the legacy ones at the unit path (an earlier
    // partial restore), with the wrong mode. The inverse must still apply the
    // snapshot's metadata instead of skipping the file.
    fs::write(&fixture.unit, LEGACY_UNIT_BYTES).unwrap();
    fs::set_permissions(&fixture.unit, fs::Permissions::from_mode(0o600)).unwrap();

    // The legacy daemon is gone after migrate; probe a copy that exists.
    let smack = smack_writable(&daemon_copy);
    let unit_copy = snapshot_copy(&snapshot, LEGACY_UNIT);
    if smack {
        set_smack(&daemon_copy, "LegacyLabel").expect("label the daemon copy");
        set_smack(&unit_copy, "LegacyLabel").expect("label the unit copy");
        set_smack(&fixture.unit, "PackageLabel").expect("label the live file");
        set_smack(&fixture.host(PACKAGE_DAEMON), "PackageLabel")
            .expect("label the package file");
    }

    let plan = fixture.remove_plan();
    // Both restored entries name the verified snapshot copy as their label
    // source, never the live bytes they replace.
    for mutation in &plan.mutations {
        if mutation.description.starts_with(remove_migrated::STEP_RESTORE_UNIT)
            || mutation.description.starts_with(remove_migrated::STEP_RESTORE_FILE)
        {
            let source = mutation
                .xattr_source
                .as_deref()
                .unwrap_or_else(|| panic!("{} has no label source", mutation.description));
            assert!(
                source.starts_with(&snapshot),
                "{} takes its labels from {}",
                mutation.description,
                source.display()
            );
            assert!(
                mutation.preserve_xattrs,
                "{} would not copy labels at all",
                mutation.description
            );
        }
    }
    let unit_entry = plan
        .remove_migration
        .as_ref()
        .unwrap()
        .unit
        .clone()
        .expect("the unit restore");
    assert_eq!(unit_entry.mode, 0o644);
    let daemon_entry = plan
        .remove_migration
        .as_ref()
        .unwrap()
        .restore
        .iter()
        .find(|entry| entry.path == LEGACY_DAEMON)
        .expect("the daemon restore")
        .clone();
    assert_eq!(daemon_entry.mode, 0o750);

    let receipt = fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");
    // The recreated daemon carries the snapshotted mode, not the bundle's.
    let daemon_mode = fs::metadata(&fixture.legacy_daemon).unwrap().mode() & 0o7777;
    assert_eq!(daemon_mode, 0o750, "the recreated file kept its old mode");
    // The already-present unit kept its bytes and took the snapshot's mode.
    let unit_mode = fs::metadata(&fixture.unit).unwrap().mode() & 0o7777;
    assert_eq!(unit_mode, 0o644, "the already-present file kept its old mode");
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    if smack {
        assert_eq!(smack_of(&fixture.legacy_daemon).as_deref(), Some("LegacyLabel"));
        assert_eq!(
            smack_of(&fixture.unit).as_deref(),
            Some("LegacyLabel"),
            "the restored unit kept the package's label instead of the snapshot's"
        );
    }
}

/// The snapshot copy is the recorded label state. A live label it does not
/// carry must not survive the restore, or a package label would outlive the
/// package.
#[test]
fn a_live_label_the_snapshot_does_not_carry_is_cleared() {
    let (fixture, _guard) = fresh("clear-label");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    let daemon_copy = fs::read_dir(snapshot.join("files"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().contains("battery_daemon"))
        .expect("the daemon's snapshot copy");
    let unit_copy = snapshot_copy(&snapshot, LEGACY_UNIT);
    if !smack_writable(&daemon_copy) {
        return;
    }
    clear_smack(&daemon_copy);
    clear_smack(&unit_copy);

    fs::write(&fixture.unit, LEGACY_UNIT_BYTES).unwrap();
    fs::set_permissions(&fixture.unit, fs::Permissions::from_mode(0o600)).unwrap();
    set_smack(&fixture.unit, "PackageLabel").expect("label the live file");

    let plan = fixture.remove_plan();
    fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(
        smack_of(&fixture.unit),
        None,
        "a live label the snapshot does not carry survived the restore"
    );
}

/// Finding 10: a receipt set that cannot be read is never treated as empty. An
/// empty keep set would delete the migration snapshot a live receipt names, so
/// the prune is skipped instead.
#[test]
fn an_unreadable_receipt_set_never_prunes_a_referenced_snapshot() {
    let (fixture, _guard) = fresh("prune");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    assert!(snapshot.is_dir());

    // An unrelated receipt that cannot be read: a directory where a receipt
    // document belongs makes `Installed::all` fail even for a privileged test
    // runner (no permission bit can hide it). It appears while the legacy unit
    // starts — after every check the transaction makes, before the prune — so
    // the failure is the prune's and nothing else.
    let plan = fixture.remove_plan();
    let state = fixture.seams.join("units");
    fs::write(state.join("break-installed"), b"").unwrap();
    let receipt = fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");
    assert!(
        snapshot.is_dir(),
        "the snapshot a restored receipt names was pruned"
    );
    let legacy = Installed::load(&fixture.paths, LEGACY_ID)
        .unwrap()
        .expect("the legacy receipt is restored");
    for file in &legacy.files {
        let backup = file.backup.as_deref().expect("a legacy file record");
        assert!(Path::new(backup).is_file(), "{backup}");
    }
    assert!(
        receipt
            .soft_warnings
            .iter()
            .any(|warning| warning.contains("were not pruned")),
        "the receipt does not say the prune was skipped: {:?}",
        receipt.soft_warnings
    );
}

// ---------------------------------------------------------------------------
// Delta review, round 2
// ---------------------------------------------------------------------------

/// Delta review finding 2: the inverse issues the restored receipt's MICOM
/// grant before any restored service is enabled or started, and revokes the
/// migrated package's grant only after the new unit is stopped — the order the
/// generic removal path uses. A granted operation the broker catalog knows is
/// enough to observe the issuance: the broker reload it triggers is what the
/// fake `systemctl` logs.
#[test]
fn the_restored_grant_is_issued_before_the_restored_service_starts() {
    let (fixture, _guard) = fresh("micom-order");
    fixture.migrate();

    // The broker catalog owns the operation; the retained receipt records it, so
    // the inverse has to issue a grant before the unit starts.
    let mut policy = scourge_core::micom::PolicyFile::default();
    policy.operations.insert(
        "battery.preheat".into(),
        scourge_core::micom::Operation {
            argv: vec!["/bin/true".into()],
            max_args: 0,
            requires: vec!["park".into()],
            description: "test".into(),
        },
    );
    scourge_core::micom::save(&fixture.paths, &policy).unwrap();
    let mut installed = fixture.receipt();
    installed
        .replaced_receipts
        .iter_mut()
        .find(|receipt| receipt.legacy_id == LEGACY_ID)
        .expect("the retained legacy receipt")
        .micom = vec!["battery.preheat".into()];
    installed.save(&fixture.paths).unwrap();

    let plan = fixture.remove_plan();
    let restored_ids: Vec<String> = plan
        .remove_migration
        .as_ref()
        .expect("the inverse facts")
        .receipts
        .iter()
        .map(|receipt| receipt.id.clone())
        .collect();
    assert_eq!(restored_ids, vec![LEGACY_ID.to_string()]);
    fixture.reset_log();
    let receipt = fixture.remove(&plan).expect("the inverse commits");
    assert_eq!(receipt.status, "ok");

    // The grant the restored receipt records exists again, and the migrated
    // package's grant is gone.
    assert_eq!(
        scourge_core::micom::operations_for(&fixture.paths, LEGACY_ID).unwrap(),
        vec!["battery.preheat".to_string()]
    );
    assert!(scourge_core::micom::operations_for(&fixture.paths, PACKAGE)
        .unwrap()
        .is_empty());

    let lines = fixture.log_lines();
    let issued = lines
        .iter()
        .position(|line| line == "try-restart scourge-micomd.service")
        .unwrap_or_else(|| panic!("no broker reload in:\n{}", fixture.systemctl_log()));
    let started = lines
        .iter()
        .position(|line| *line == format!("start {UNIT}"))
        .unwrap_or_else(|| panic!("no legacy start in:\n{}", fixture.systemctl_log()));
    assert!(
        issued < started,
        "the restored grant was issued after its unit started:\n{}",
        fixture.systemctl_log()
    );
}

/// Delta review finding 3: the receipt's captured state for the snapshot's unit
/// is what cross-checks the snapshot. A deleted entry used to let the snapshot's
/// values through unchecked, so a missing entry is a rewritten record: a stale
/// plan that writes nothing.
#[test]
fn a_missing_service_state_entry_is_a_stale_plan_with_no_writes() {
    let (fixture, _guard) = fresh("service-state-missing");
    fixture.migrate();
    let mut receipt = fixture.receipt();
    receipt
        .replaced_service_states
        .retain(|state| state.unit != UNIT);
    assert!(receipt
        .replaced_service_states
        .iter()
        .all(|state| state.unit != UNIT));
    receipt.save(&fixture.paths).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a receipt without the captured state is refused");
    let text = error_text(&error);
    assert!(text.contains("records no captured state"), "{text}");
    assert!(text.contains(UNIT), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a rewritten record is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.marker.exists());
}

/// Delta review finding 4: containment is not lexical. A snapshot document whose
/// copy is `<snapshot>/files/../../escape` starts with the snapshot path as a
/// `Path` and is not inside it, so the plan resolves the copy and refuses a
/// restore that would read bytes from outside the snapshot.
#[test]
fn a_snapshot_copy_outside_the_snapshot_is_refused_with_no_writes() {
    let (fixture, _guard) = fresh("escape");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    let document_path = snapshot.join("snapshot.json");
    let original = fs::read(&document_path).unwrap();
    let mut document: serde_json::Value = serde_json::from_slice(&original).unwrap();
    // The same bytes, size and mode, one directory above the snapshot: only the
    // resolved path can tell the difference.
    let entry = document["managed"][0].clone();
    let copy = PathBuf::from(entry["copy"].as_str().unwrap());
    let escape = snapshot.parent().unwrap().join("escape");
    fs::copy(&copy, &escape).unwrap();
    fs::set_permissions(
        &escape,
        fs::Permissions::from_mode(entry["mode"].as_u64().unwrap() as u32),
    )
    .unwrap();
    assert_eq!(
        sha256_file(&escape).unwrap(),
        entry["sha256"].as_str().unwrap(),
        "the escape copy must match the recorded bytes, so only containment stops it"
    );
    let tampered = format!(
        "{}/files/../../{}",
        snapshot.display(),
        escape.file_name().unwrap().to_string_lossy()
    );
    document["managed"][0]["copy"] = json!(tampered);
    fs::write(&document_path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();

    let before = fixture.machine_tree();
    fixture.reset_log();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a copy outside the snapshot is refused");
    let text = error_text(&error);
    assert!(text.contains("outside the snapshot"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a path outside the snapshot is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());

    // The document and the copy are intact again: the refusal was the escape,
    // not a stale record.
    fs::remove_file(&escape).unwrap();
    fs::write(&document_path, &original).unwrap();
    fixture.remove_plan();
}

/// Delta review finding 5, inventory: a package file that is gone is the same
/// class as one that changed — both surfaces promise `409 stale_plan` — so the
/// plan refuses it as a stale plan and writes nothing.
#[test]
fn a_missing_package_file_is_a_stale_plan_with_no_writes() {
    let (fixture, _guard) = fresh("missing-file");
    fixture.migrate();
    fs::remove_file(fixture.host(PACKAGE_DAEMON)).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a missing package file is refused");
    let text = error_text(&error);
    assert!(text.contains(PACKAGE_DAEMON), "{text}");
    assert!(text.contains("re-plan the removal"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a missing basis file is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}

/// Delta review finding 5, host QML: the patched host file is a basis file, so a
/// deleted one is a stale plan and not a plain failure.
#[test]
fn a_missing_host_qml_is_a_stale_plan_with_no_writes() {
    let (fixture, _guard) = fresh("missing-host-qml");
    fixture.migrate();
    fs::remove_file(&fixture.host_qml).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a missing host QML is refused");
    let text = error_text(&error);
    assert!(text.contains("host QML"), "{text}");
    assert!(text.contains("re-plan the removal"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a missing basis file is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.marker.exists());
}

/// Delta review finding 5, snapshot: a snapshot whose document or directory is
/// gone is a stale plan, not a plain error, and nothing is written.
#[test]
fn a_missing_snapshot_is_a_stale_plan_with_no_writes() {
    let (fixture, _guard) = fresh("missing-snapshot");
    fixture.migrate();
    let record = fixture
        .receipt()
        .migration
        .clone()
        .expect("a migration record");
    let snapshot = PathBuf::from(&record.snapshot);
    let document_path = snapshot.join("snapshot.json");
    let original = fs::read(&document_path).unwrap();

    // The document is gone: the snapshot cannot be verified at all.
    fs::remove_file(&document_path).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a missing snapshot document is refused");
    let text = error_text(&error);
    assert!(text.contains("restore point"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a missing snapshot is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());

    // The whole directory is gone: the same class of refusal.
    fs::write(&document_path, &original).unwrap();
    fs::remove_dir_all(&snapshot).unwrap();
    let before = fixture.machine_tree();
    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a missing snapshot directory is refused");
    let text = error_text(&error);
    assert!(text.contains("restore point"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a missing snapshot is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert!(fixture.marker.exists());
}

/// Delta review finding 5, adoption snapshot: a migrated receipt that reuses an
/// A1 adoption restores from the adoption's own snapshot, so its deletion is the
/// same stale plan as a changed basis file.
#[test]
fn a_missing_adoption_snapshot_is_a_stale_plan_with_no_writes() {
    let _guard = env_lock();
    let mut fixture = Fixture::new("missing-adoption");
    // No declared probe: this test needs the adoption receipt and its snapshot,
    // not a fixed port the rest of the workspace may be using.
    fixture.write_catalog_without_probe();
    fixture.write_bundle();
    fixture.install_seams();
    let adopted = fixture.adopt();
    let adoption_snapshot = PathBuf::from(
        adopted
            .adoption_backup
            .clone()
            .expect("the adoption names a snapshot"),
    );
    assert!(adoption_snapshot.is_dir());
    fixture.migrate();
    fs::remove_dir_all(&adoption_snapshot).unwrap();
    let before = fixture.machine_tree();
    fixture.reset_log();

    let error = remove_migrated::plan(&fixture.paths, &gates(), &fixture.remove_request(true))
        .expect_err("a missing adoption snapshot is refused");
    let text = error_text(&error);
    assert!(text.contains("adoption snapshot"), "{text}");
    assert!(
        scourge_core::transaction::is_stale_plan(&error),
        "a missing restore point is a stale plan: {text}"
    );
    assert_eq!(
        fixture.machine_tree(),
        before,
        "the refusal wrote to the device"
    );
    assert_eq!(fixture.systemctl_log(), "", "the refusal talked to systemctl");
    assert!(fixture.marker.exists());
}

/// Delta review finding 6: a same-hash file is journaled `already-present`, and
/// applying the snapshot's metadata to it is a change of its own. It gets the
/// same rollback record as a write, so a later failure puts the pre-removal
/// metadata back instead of leaving the snapshot's mode on a file the rollback
/// claims to have restored.
#[test]
fn a_later_failure_restores_the_metadata_of_an_already_present_file() {
    let (fixture, _guard) = fresh("metadata-rollback");
    fixture.migrate();
    // The unit already holds the legacy bytes (an earlier partial restore) with
    // a mode only the pre-removal file had.
    fs::write(&fixture.unit, LEGACY_UNIT_BYTES).unwrap();
    fs::set_permissions(&fixture.unit, fs::Permissions::from_mode(0o600)).unwrap();

    let plan = fixture.remove_plan();
    // The unit is a snapshot restore, so its metadata comes from the entry.
    let unit = plan
        .remove_migration
        .as_ref()
        .expect("the inverse facts")
        .unit
        .clone()
        .expect("the unit restore");
    assert_eq!(unit.mode, 0o644);
    // A later step fails: the legacy unit cannot start, so the whole inverse
    // rolls back.
    fixture.fail_legacy_start();
    fixture.reset_log();
    let error = fixture
        .remove(&plan)
        .expect_err("a failed legacy start rolls the inverse back");
    assert!(error_text(&error).contains(UNIT), "{error:#}");

    // The bytes and the metadata are back to what they were before the attempt.
    assert_eq!(fs::read(&fixture.unit).unwrap(), LEGACY_UNIT_BYTES);
    let mode = fs::metadata(&fixture.unit).unwrap().mode() & 0o7777;
    assert_eq!(
        mode, 0o600,
        "the rollback kept the snapshot's mode on an already-present file"
    );
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}

/// Delta review finding 7: `restore_services` used to return the list a rollback
/// needs only after every unit was up, so a failure on the second unit left the
/// first one running. Each unit is recorded as it goes back and the rollback
/// retires exactly what the failed attempt started.
#[test]
fn a_failed_second_restored_unit_retires_the_first() {
    let (fixture, _guard) = fresh("partial-services");
    fixture.migrate();
    // Two units the replacement retired, both captured active and enabled. The
    // second one's daemon is broken, so its start fails. The fake `systemctl`
    // tracks the state files only, which is all this order needs.
    let mut installed = fixture.receipt();
    for unit in [TWEAKS_UNIT, MANAGED_UNIT] {
        installed
            .replaced_service_states
            .push(scourge_core::transaction::ServicePriorState {
                unit: unit.into(),
                enabled: Some(true),
                active: Some(true),
            });
    }
    installed.save(&fixture.paths).unwrap();

    let plan = fixture.remove_plan();
    assert_eq!(
        plan.remove_migration
            .as_ref()
            .expect("the inverse facts")
            .service_states
            .len(),
        2
    );
    fixture.fail_start(MANAGED_UNIT);
    fixture.reset_log();
    let error = fixture
        .remove(&plan)
        .expect_err("the second restored unit fails and the inverse rolls back");
    assert!(error_text(&error).contains(MANAGED_UNIT), "{error:#}");

    // The first unit was started by the failed attempt, so the rollback stops
    // and disables it again: the migration left both retired.
    assert!(
        !fixture.unit_active_for(TWEAKS_UNIT),
        "the restored unit of the failed attempt is still running:\n{}",
        fixture.systemctl_log()
    );
    assert!(
        !fixture
            .seams
            .join("units")
            .join(format!("{TWEAKS_UNIT}.enabled"))
            .exists(),
        "the restored unit of the failed attempt is still enabled"
    );
    assert!(!fixture.unit_active_for(MANAGED_UNIT));
    // The removal was withdrawn: the migrated receipt, the snapshot and the
    // marker are back.
    assert!(fixture.receipt().migration.is_some());
    assert!(fixture.marker.exists());
}
