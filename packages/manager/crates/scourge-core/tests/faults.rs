// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Host-level fault injection for the transaction commit boundary (WS5).
//!
//! Each case copies a settled pre-state, runs the operation in a **child
//! process** that aborts at a named failpoint (`SCOURGE_TEST_CRASH_AT`), runs
//! `Engine::recover()` in this process, and compares a whole-state snapshot to
//! the pre-state or to the state a natural run produces. Never a mix.
//!
//! What the snapshot covers: every file under the fixture root with its bytes
//! and mode, the installed receipts and `receipts/last.json` (normalized for
//! the clock, the transaction id and the fixture path), the registry and
//! layout documents, the MICOM policy and token set, and the backups an
//! installed receipt still references.
//!
//! Excluded, with reasons: `state/transactions/**` (recovery's own journal),
//! the `<txn>.json` receipts (asserted as a commit marker instead), lock files
//! (created by whichever process took the lock), `state/registry.rev` (a
//! monotone generation counter, asserted monotone instead), the MICOM *token
//! values* (random per issuance; presence and agreement with the policy are
//! compared), and backups nothing references (an aborted transaction's scratch).
//!
//! Run with: `cargo test -p scourge-core --features test-hooks --test faults`

#![cfg(all(feature = "test-hooks", debug_assertions))]

use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::manifest::Bundle;
use scourge_core::state::{Installed, Paths};
use scourge_core::transaction::{
    build_plan_with, pending_transaction, DirectorySpec, Engine,
};
use scourge_core::util::sha256_bytes;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Set on the child so it knows it is the injected-crash driver.
const CHILD_ENV: &str = "SCOURGE_FAULT_CHILD";
/// Name of the child driver test the parent re-executes.
const CHILD_TEST: &str = "crash_child_driver";
/// Marker the hook prints before aborting (see `scourge_core::failpoint`).
const CRASH_MARKER: &str = "SCOURGE-TEST-CRASH";

// ---------------------------------------------------------------------------
// Operations under test
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// Install over an existing managed file: the backup path.
    Apply,
    /// Remove an installed package: restore the pre-install bytes.
    Remove,
    /// Install a package that `replaces` an installed one.
    Replace,
    /// Adopt a legacy inventory, which stops the owner's service first.
    Adopt,
    /// Install into a directory tree the pre-state does not have: one planned
    /// directory plus parents the write would create implicitly.
    Dirs,
    /// Install a `removable: false` package over an existing file: the plan is
    /// not retained, so the commit drops its transaction backup.
    Bare,
}

impl Op {
    const ALL: [Op; 6] = [
        Op::Apply,
        Op::Remove,
        Op::Replace,
        Op::Adopt,
        Op::Dirs,
        Op::Bare,
    ];

    fn name(self) -> &'static str {
        match self {
            Op::Apply => "apply",
            Op::Remove => "remove",
            Op::Replace => "replace",
            Op::Adopt => "adopt",
            Op::Dirs => "dirs",
            Op::Bare => "bare",
        }
    }

    fn parse(name: &str) -> Op {
        Op::ALL
            .into_iter()
            .find(|op| op.name() == name)
            .unwrap_or_else(|| panic!("unknown fault operation {name}"))
    }

    /// Failpoints this operation must reach. Anything in
    /// [`scourge_core::failpoint::POINTS`] that is absent here is asserted
    /// *unreachable* for this operation.
    fn asserted_points(self) -> &'static [&'static str] {
        match self {
            Op::Remove => &[
                "pre-sweep",
                "post-link",
                "post-sweep",
                "pre-backup",
                "post-backup",
                "pre-intent",
                "post-intent",
                "pre-write",
                "post-write",
                "pre-registry",
                "post-registry",
                "pre-receipt",
                "post-receipt",
            ],
            Op::Apply | Op::Dirs | Op::Bare => &[
                "pre-backup",
                "post-backup",
                "pre-intent",
                "post-intent",
                "pre-write",
                "post-write",
                "pre-registry",
                "post-registry",
                "pre-receipt",
                "post-receipt",
            ],
            Op::Replace => &[
                "pre-backup",
                "post-backup",
                "pre-intent",
                "post-intent",
                "pre-write",
                "post-write",
                "pre-replace",
                "post-replace",
                "pre-registry",
                "post-registry",
                "pre-receipt",
                "post-receipt",
            ],
            Op::Adopt => &["adopt-stop", "adopt-save", "adopt-saved"],
        }
    }

    fn unreachable_points(self) -> Vec<&'static str> {
        scourge_core::failpoint::POINTS
            .iter()
            .copied()
            .filter(|point| !self.asserted_points().contains(point))
            .collect()
    }

    /// Which durable state a crash at `point` must recover to.
    fn expected_state(self, point: &str) -> Expected {
        match (self, point) {
            // The receipt write is the commit point: before it the state
            // rolls back, after it recovery completes the transaction.
            (_, "post-receipt") | (Op::Adopt, "adopt-saved") => Expected::New,
            _ => Expected::Old,
        }
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expected {
    Old,
    New,
}

impl Expected {
    fn as_str(self) -> &'static str {
        match self {
            Expected::Old => "pre-state",
            Expected::New => "post-state",
        }
    }
}

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct Fixture {
    /// A settled pre-state root, copied for every case.
    pre: PathBuf,
    /// Bundle the operation installs; outside the fixture root.
    bundle: PathBuf,
    package: String,
    legacy: String,
}

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-faults-{prefix}-{}-{}-{}",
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

fn test_gates() -> Gates {
    Gates {
        schema: 1,
        firmware: "TEST".into(),
        generated_by: "test".into(),
        binary_order: Vec::new(),
        binaries: Vec::new(),
        smack_permissive: SmackGate {
            script: "/etc/smack_setup.sh".into(),
            flag: "/etc/smack_permissive".into(),
            flag_text: "flag\n".into(),
            stock_sha256: None,
            provisioned: false,
            replacements: Vec::new(),
        },
        limits: Limits {
            max_payload_file_bytes: 4096,
            max_total_backup_bytes: 65536,
            free_space_margin_bytes: 0,
        },
    }
}

fn park(paths: &Paths) {
    fs::write(
        scourge_core::vehicle::vehicle_path(paths),
        r#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
}

/// An OEM occupancy capture, without which layout publication is a soft
/// activation-pending condition and no `ui/layout.json` exists at all.
fn capture_oem(paths: &Paths) {
    fs::create_dir_all(paths.root.join("ui")).unwrap();
    fs::write(
        paths.root.join("ui/oem_layout.json"),
        serde_json::to_vec_pretty(&json!({
            "pages": 2, "cells_per_page": 4, "occupied": [], "all_apps": true
        }))
        .unwrap(),
    )
    .unwrap();
}

/// A MICOM catalog entry the fixtures request, so grant issue/revoke is live.
fn micom_catalog(paths: &Paths) {
    let mut policy = scourge_core::micom::PolicyFile::default();
    policy.operations.insert(
        "battery.preheat".into(),
        scourge_core::micom::Operation {
            argv: vec!["/bin/true".into()],
            max_args: 0,
            requires: Vec::new(),
            description: "test".into(),
        },
    );
    scourge_core::micom::save(paths, &policy).unwrap();
}

/// Publish registry and layout so the pre-state is a *settled* manager state.
/// Without this, the first rollback would create `ui/registry/*.json` that the
/// pre-state never had, and every old-state comparison would report a
/// difference that is really "derived state was never published yet".
fn settle(paths: &Paths) {
    let revision = paths.bump_registry_rev().unwrap();
    scourge_core::registry::publish(paths, revision).unwrap();
    scourge_core::layout::publish(paths, revision).unwrap();
}

/// Build a bundle. Schema 1 keeps the free-form destinations (`/etc/...`);
/// schema 2 restricts a package-scoped manifest to its own directories, which
/// the replace fixture honours.
fn make_bundle(
    root: &Path,
    name: &str,
    schema: u32,
    files: &[(&str, &[u8])],
    mutate: impl FnOnce(&mut Value),
) -> PathBuf {
    let bundle = root.join(name);
    fs::create_dir_all(bundle.join("payload")).unwrap();
    let mut payload = Vec::new();
    let mut specs = Vec::new();
    for (index, (destination, data)) in files.iter().enumerate() {
        let file = format!("p{index}");
        fs::write(bundle.join("payload").join(&file), data).unwrap();
        payload.push(json!({
            "path": file,
            "sha256": sha256_bytes(data),
            "size": data.len(),
        }));
        specs.push(json!({
            "payload": file,
            "destination": destination,
            "sha256": sha256_bytes(data),
            "size": data.len(),
            "mode": 420,
            "prior": {"kind": "absent"},
        }));
    }
    let mut manifest = json!({
        "schema": schema,
        "id": name,
        "version": "1.0.0",
        "class": "app",
        "display_name": name,
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "removable": true,
        "payload": payload,
        "files": specs,
    });
    if schema >= 2 {
        manifest["scope"] = json!("package");
        manifest["lineage"] = json!(format!("scourge.{name}"));
    }
    mutate(&mut manifest);
    fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    bundle
}

const APPLY_FILE: &str = "/etc/faults.conf";
const APPLY_PRIOR: &[u8] = b"prior-bytes\n";
const REMOVE_UNIT: &str = "/etc/systemd/system/demo.service";
const REMOVE_UNIT_BODY: &[u8] = b"[Unit]\nDescription=demo\n";
const REPLACE_OLD_FILE: &str = "/app/share/scourge/packages/old/file";
const REPLACE_NEW_FILE: &str = "/app/share/scourge/packages/new/file";
const LEGACY_BIN: &str = "/rw_data/legacy/bin";
/// A destination whose whole parent chain has to be created by the write.
const DIRS_FILE: &str = "/etc/faults-dirs/nested/one/faults.conf";
/// A destination that already exists, so this plan also takes a backup.
const DIRS_PRIOR_FILE: &str = "/etc/faults-existing.conf";
const DIRS_PRIOR: &[u8] = b"prior-bytes\n";
/// A directory the plan itself declares, outside the file's tree. `/opt`
/// above it is not a valid destination on its own, so it can only be recorded
/// as an implicit parent.
const DIRS_EXPLICIT: &str = "/opt/faults-explicit";

/// What the transaction creates on its way to `DIRS_FILE` and `DIRS_EXPLICIT`:
/// the file's parents are implicit, `DIRS_EXPLICIT` comes from
/// `plan.directories`, and `/opt` is an implicit parent above an allowlisted
/// root.
fn created_dirs_for_fixture() -> &'static [&'static str] {
    &[
        "/etc/faults-dirs",
        "/etc/faults-dirs/nested",
        "/etc/faults-dirs/nested/one",
        "/opt",
        DIRS_EXPLICIT,
    ]
}

/// Resolve a destination the way the engine records it, without the
/// destination allowlist (which rejects a bare `/opt`).
fn fixture_path(root: &Path, destination: &str) -> PathBuf {
    root.join(destination.trim_start_matches('/'))
}
const LEGACY_UNIT: &str = "legacy-daemon.service";

fn fixture(op: Op, base: &Path) -> Fixture {
    let pre = base.join("pre");
    fs::create_dir_all(&pre).unwrap();
    let paths = Paths::for_test(&pre);
    paths.ensure_dirs().unwrap();
    park(&paths);
    capture_oem(&paths);
    // The fake systemd writes its markers here; the directory itself must be
    // part of the pre-state so it is never a spurious difference.
    fs::create_dir_all(pre.join("service-state")).unwrap();
    let bundles = base.join("bundles");
    fs::create_dir_all(&bundles).unwrap();

    match op {
        Op::Apply => {
            let host = paths.host(APPLY_FILE).unwrap();
            fs::create_dir_all(host.parent().unwrap()).unwrap();
            fs::write(&host, APPLY_PRIOR).unwrap();
            fs::set_permissions(&host, fs::Permissions::from_mode(0o644)).unwrap();
            let bundle = make_bundle(&bundles, "demo", 1, &[(APPLY_FILE, b"new-bytes\n")], |manifest| {
                manifest["files"][0]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(APPLY_PRIOR)});
            });
            settle(&paths);
            Fixture {
                pre,
                bundle,
                package: "demo".into(),
                legacy: String::new(),
            }
        }
        Op::Remove => {
            // Pre-state: `demo` already installed by a natural apply *over an
            // existing file*, so the install left a backup under
            // `backups/demo/<install-txn>` that the removal has to drop too.
            // It also owns a unit and two wants links, so the sweep crash
            // points compare a pre-state that actually has links.
            let host = paths.host(APPLY_FILE).unwrap();
            fs::create_dir_all(host.parent().unwrap()).unwrap();
            fs::write(&host, APPLY_PRIOR).unwrap();
            let bundle = make_bundle(
                &bundles,
                "demo",
                1,
                &[
                    (APPLY_FILE, b"new-bytes\n"),
                    (REMOVE_UNIT, REMOVE_UNIT_BODY),
                ],
                |manifest| {
                    manifest["files"][0]["prior"] =
                        json!({"kind": "sha256", "value": sha256_bytes(APPLY_PRIOR)});
                },
            );
            let fixture = Fixture {
                pre: pre.clone(),
                bundle,
                package: "demo".into(),
                legacy: String::new(),
            };
            run_operation(Op::Apply, &pre, &fixture).expect("remove fixture install");
            for wants in ["multi-user.target.wants", "graphical.target.wants"] {
                let dir = pre.join("etc/systemd/system").join(wants);
                fs::create_dir_all(&dir).unwrap();
                std::os::unix::fs::symlink("../demo.service", dir.join("demo.service"))
                    .unwrap();
            }
            settle(&paths);
            Fixture {
                bundle: bundles.join("demo"),
                ..fixture
            }
        }
        Op::Replace => {
            // Pre-state: `old` installed with a grant and a managed file.
            let old_bundle = make_bundle(&bundles, "old", 2, &[(REPLACE_OLD_FILE, b"old-bytes\n")], |m| {
                m["permissions"] = json!({"micom": [{
                    "binary": "/bin/true", "operations": ["battery.preheat"], "reason": "test"
                }]});
            });
            micom_catalog(&paths);
            let fixture = Fixture {
                pre: pre.clone(),
                bundle: old_bundle,
                package: "old".into(),
                legacy: String::new(),
            };
            run_operation(Op::Apply, &pre, &fixture).expect("replace fixture install");
            settle(&paths);
            let new_bundle = make_bundle(&bundles, "new", 2, &[(REPLACE_NEW_FILE, b"new-bytes\n")], |m| {
                m["relations"] = json!({"replaces": [{"id": "old", "range": ">=1.0.0"}]});
                m["permissions"] = json!({"micom": [{
                    "binary": "/bin/true", "operations": ["battery.preheat"], "reason": "test"
                }]});
            });
            Fixture {
                pre,
                bundle: new_bundle,
                package: "new".into(),
                legacy: String::new(),
            }
        }
        Op::Bare => {
            let host = paths.host(APPLY_FILE).unwrap();
            fs::create_dir_all(host.parent().unwrap()).unwrap();
            fs::write(&host, APPLY_PRIOR).unwrap();
            let bundle = make_bundle(&bundles, "bare", 1, &[(APPLY_FILE, b"new-bytes\n")], |manifest| {
                manifest["removable"] = json!(false);
                manifest["files"][0]["prior"] =
                    json!({"kind": "sha256", "value": sha256_bytes(APPLY_PRIOR)});
            });
            settle(&paths);
            Fixture {
                pre,
                bundle,
                package: "bare".into(),
                legacy: String::new(),
            }
        }
        Op::Dirs => {
            let host = fixture_path(&pre, DIRS_PRIOR_FILE);
            fs::create_dir_all(host.parent().unwrap()).unwrap();
            fs::write(&host, DIRS_PRIOR).unwrap();
            let bundle = make_bundle(
                &bundles,
                "dirs",
                1,
                &[
                    (DIRS_PRIOR_FILE, b"updated-bytes\n"),
                    (DIRS_FILE, b"dirs-bytes\n"),
                ],
                |manifest| {
                    manifest["files"][0]["prior"] =
                        json!({"kind": "sha256", "value": sha256_bytes(DIRS_PRIOR)});
                },
            );
            settle(&paths);
            Fixture {
                pre,
                bundle,
                package: "dirs".into(),
                legacy: String::new(),
            }
        }
        Op::Adopt => {
            // A legacy inventory with one managed file, one owner-data tree,
            // and a service that is running when the adoption starts.
            let inventory = paths.host("/rw_data/legacy").unwrap();
            fs::create_dir_all(inventory.join("config")).unwrap();
            fs::write(inventory.join("bin"), b"legacy-bytes\n").unwrap();
            fs::set_permissions(
                inventory.join("bin"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            fs::write(inventory.join("config/keep"), b"owner-bytes\n").unwrap();
            let data = fs::read(inventory.join("bin")).unwrap();
            let catalog = json!({
                "schema": 2,
                "packages": [{
                    "legacy_id": "legacy",
                    "package": "legacy-app",
                    "version": "1.0.0",
                    "lineage": "scourge.legacy-app",
                    "display_name": "Legacy",
                    "inventory_path": "/rw_data/legacy",
                    "service": LEGACY_UNIT,
                    "service_probe": Value::Null,
                    "sets": [{
                        "set_id": "s2-faults",
                        "set_source": format!("legacy-installer:{}", "a".repeat(64)),
                        "capture_status": "captured",
                        // A complete captured set: exact hash, size and mode.
                        "files": [{
                            "path": LEGACY_BIN,
                            "sha256": sha256_bytes(&data),
                            "size": data.len(),
                            "mode": 493
                        }],
                        "external_files": [],
                        "owner_links": [],
                        "owner_data": ["/rw_data/legacy/config"],
                        "accounts": []
                    }],
                    "host_variants": [],
                    "restore_source": "/rw_data/legacy/backup/latest",
                    "migration": {},
                    "provides": []
                }]
            });
            fs::write(
                paths.legacy_catalog_path(),
                serde_json::to_vec_pretty(&catalog).unwrap(),
            )
            .unwrap();
            let state = pre.join("service-state");
            fs::write(state.join(format!("active-{LEGACY_UNIT}")), b"").unwrap();
            fs::write(state.join(format!("enabled-{LEGACY_UNIT}")), b"").unwrap();
            settle(&paths);
            Fixture {
                pre,
                bundle: bundles,
                package: "legacy-app".into(),
                legacy: "legacy".into(),
            }
        }
    }
}

impl Fixture {
    fn from_env() -> Fixture {
        Fixture {
            pre: PathBuf::new(),
            bundle: PathBuf::from(std::env::var("SCOURGE_FAULT_BUNDLE").unwrap()),
            package: std::env::var("SCOURGE_FAULT_PACKAGE").unwrap(),
            legacy: std::env::var("SCOURGE_FAULT_LEGACY").unwrap_or_default(),
        }
    }
}

/// Run the operation the named op performs. Shared by the parent (natural
/// post-state) and the child (injected crash).
fn run_operation(op: Op, root: &Path, fixture: &Fixture) -> anyhow::Result<()> {
    let paths = Paths::for_test(root);
    let engine = Engine::for_test(&paths);
    match op {
        Op::Apply | Op::Replace | Op::Bare => {
            let bundle = Bundle::open(&fixture.bundle)?;
            let plan = build_plan_with(&bundle, &test_gates(), &paths, None, "unsigned", None)?;
            let mut consent = scourge_core::warnings::consent_for(
                &plan.warnings,
                &scourge_core::warnings::acceptance_values(&plan.warnings),
                true,
            )
            .unwrap();
            consent.plan_id = plan.plan_id.clone();
            consent.consent_fp = plan.consent_fp.clone();
            engine.apply_consented(&plan, &consent)?;
        }
        Op::Remove => {
            // This fixture owns a unit, so the child needs a working fake
            // systemctl even though the harness sets SCOURGE_NO_SYSTEMD for
            // the other operations.
            let systemctl = std::env::var_os("SCOURGE_SYSTEMCTL")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("systemctl"));
            let mut removal = Engine::new(&paths);
            removal.no_systemd = false;
            removal.systemctl = systemctl;
            removal.remove_confirm = Duration::from_millis(300);
            removal.remove(&fixture.package)?;
        }
        Op::Dirs => {
            let bundle = Bundle::open(&fixture.bundle)?;
            let mut plan = build_plan_with(&bundle, &test_gates(), &paths, None, "unsigned", None)?;
            // The only production source of `plan.directories` is the WiFi
            // namespace composite; adding one here exercises the same
            // apply/rollback/recovery path without inventing a migration.
            plan.directories.push(DirectorySpec {
                path: DIRS_EXPLICIT.into(),
                mode: 0o755,
                uid: 0,
                gid: 0,
            });
            // `apply` skips the consent re-check, which no longer matches a
            // hand-extended plan; every other gate in `apply_inner` still runs.
            engine.apply(&plan)?;
        }
        Op::Adopt => {
            scourge_core::adopt::adopt(&paths, &fixture.legacy, true)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Fake systemd: only adoption asks for it, and its effect must be in the
// snapshot, so the markers live under the fixture root.
// ---------------------------------------------------------------------------

fn fake_systemctl() -> PathBuf {
    static SCRIPT: OnceLock<PathBuf> = OnceLock::new();
    SCRIPT
        .get_or_init(|| {
            let dir = unique("systemctl");
            let script = dir.join("systemctl");
            fs::write(
                &script,
                "#!/bin/sh\n\
                 # SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors\n\
                 # SPDX-License-Identifier: AGPL-3.0-only\n\
                 state=$SCOURGE_FAULT_STATE\n\
                 printf '%s\\n' \"$*\" >> \"$state/log.txt\"\n\
                 cmd=$1\n\
                 shift\n\
                 unit=\"\"\n\
                 quiet=0\n\
                 for arg in \"$@\"; do\n\
                   unit=$arg\n\
                   [ \"$arg\" = \"--quiet\" ] && quiet=1\n\
                 done\n\
                 if [ \"$cmd\" = \"--no-block\" ]; then\n\
                   cmd=$1\n\
                 fi\n\
                 case \"$cmd\" in\n\
                 is-active)\n\
                   if [ -f \"$state/active-$unit\" ]; then\n\
                     [ \"$quiet\" = 1 ] || echo active\n\
                     exit 0\n\
                   else\n\
                     [ \"$quiet\" = 1 ] || echo inactive\n\
                     exit 3\n\
                   fi ;;\n\
                 is-enabled) [ -f \"$state/enabled-$unit\" ] ;;\n\
                 stop) rm -f \"$state/active-$unit\"; exit 0 ;;\n\
                 start|restart) touch \"$state/active-$unit\"; exit 0 ;;\n\
                 enable) touch \"$state/enabled-$unit\"; exit 0 ;;\n\
                 disable) rm -f \"$state/enabled-$unit\"; exit 0 ;;\n\
                 *) exit 0 ;;\n\
                 esac\n",
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            script
        })
        .clone()
}

// ---------------------------------------------------------------------------
// Whole-state snapshot
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    /// Regular files and directories outside the state documents.
    files: BTreeMap<String, String>,
    /// Installed receipts plus `receipts/last.json`, normalized.
    state: BTreeMap<String, String>,
    /// `ui/*.json` documents with the generation counter normalized.
    documents: BTreeMap<String, String>,
    /// MICOM policy: package -> sorted granted operations.
    micom: BTreeMap<String, String>,
    /// MICOM token files: package -> does the file carry the granted token.
    tokens: BTreeMap<String, String>,
    /// Backups an installed receipt references.
    backups: BTreeMap<String, String>,
    /// Directories. Compared by presence, plus the rule that a directory the
    /// expected state does not have must be empty (see [`dir_drift`]).
    dirs: BTreeMap<String, String>,
}

fn snapshot(root: &Path) -> Snapshot {
    let paths = Paths::for_test(root);
    let mut snapshot = Snapshot {
        files: BTreeMap::new(),
        state: BTreeMap::new(),
        documents: BTreeMap::new(),
        micom: BTreeMap::new(),
        tokens: BTreeMap::new(),
        backups: BTreeMap::new(),
        dirs: BTreeMap::new(),
    };
    walk(root, root, &mut snapshot);
    for entry in installed_documents(&paths) {
        snapshot.state.insert(entry.0, entry.1);
    }
    let micom = scourge_core::micom::load(&paths).unwrap_or_default();
    for (package, grant) in &micom.grants {
        let mut operations = grant.operations.clone();
        operations.sort();
        snapshot
            .micom
            .insert(package.clone(), operations.join(","));
        let token = paths.root.join("micom/tokens").join(format!("{package}.token"));
        let matches = fs::read_to_string(&token)
            .map(|text| text.trim() == grant.token)
            .unwrap_or(false);
        snapshot
            .tokens
            .insert(package.clone(), if matches { "token" } else { "MISSING" }.to_string());
    }
    snapshot
}

fn walk(root: &Path, dir: &Path, snapshot: &mut Snapshot) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let relative = path.strip_prefix(root).unwrap().to_string_lossy().to_string();
        if excluded(&relative) {
            continue;
        }
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&path).unwrap();
            snapshot.files.insert(
                relative,
                format!(
                    "symlink {:o} {}",
                    meta.mode() & 0o7777,
                    target.to_string_lossy()
                ),
            );
            continue;
        }
        if meta.is_dir() {
            if let Some(tail) = relative.strip_prefix("rw_data/scourge/backups/") {
                snapshot
                    .backups
                    .insert(format!("{}/", canonical_backup_key(tail)), "dir".into());
            } else {
                snapshot
                    .dirs
                    .insert(relative.clone(), format!("dir {:o}", meta.mode() & 0o7777));
            }
            walk(root, &path, snapshot);
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let value = format!(
            "file {:o} {}",
            meta.mode() & 0o7777,
            sha256_bytes(&bytes)
        );
        if let Some(tail) = relative.strip_prefix("rw_data/scourge/backups/") {
            // The transaction directory embeds the clock and a pid, so only
            // its position is comparable.
            snapshot
                .backups
                .insert(canonical_backup_key(tail), value);
            continue;
        }
        if relative == "rw_data/scourge/state/registry.tombstones.json" {
            // The tombstones are derived state; recovery legitimately
            // republishes them at a new monotone generation. Compare the
            // tombstone set, not the counter.
            let mut document: Value = serde_json::from_slice(&bytes).unwrap();
            if let Some(generation) = document.get_mut("generation") {
                *generation = json!("<generation>");
            }
            snapshot.files.insert(
                relative,
                serde_json::to_string_pretty(&document).unwrap(),
            );
            continue;
        }
        if relative.ends_with(".json") && relative.starts_with("rw_data/scourge/ui/") {
            let mut document: Value = serde_json::from_slice(&bytes).unwrap();
            normalize_document(&mut document, root);
            snapshot.documents.insert(
                relative,
                serde_json::to_string_pretty(&document).unwrap(),
            );
            continue;
        }
        snapshot.files.insert(relative, value);
    }
}

/// Paths the snapshot handles elsewhere, or must not compare at all.
fn excluded(relative: &str) -> bool {
    const STATE: &str = "rw_data/scourge/";
    relative.starts_with(&format!("{STATE}state/transactions"))
        || relative == format!("{STATE}state/install.lock")
        || relative == format!("{STATE}state/registry.rev.lock")
        || relative == format!("{STATE}state/registry.rev")
        || relative.starts_with(&format!("{STATE}state/receipts/"))
        || relative.starts_with(&format!("{STATE}state/installed/"))
        || relative == format!("{STATE}micom.json")
        || relative.starts_with(&format!("{STATE}micom/tokens"))
        || relative.starts_with(&format!("{STATE}logs"))
        || relative.starts_with(&format!("{STATE}audit"))
        || relative.starts_with(&format!("{STATE}jobs"))
        || relative.starts_with(&format!("{STATE}run"))
        || relative == "service-state/log.txt"
}

fn installed_documents(paths: &Paths) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut installed: Vec<PathBuf> = fs::read_dir(paths.installed())
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    installed.sort();
    for path in installed {
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        out.push((format!("installed/{name}"), normalized_json(&path, &paths.fs_root)));
    }
    let last = paths.receipts().join("last.json");
    if last.exists() {
        out.push(("receipts/last.json".into(), normalized_json(&last, &paths.fs_root)));
    }
    out
}

fn normalized_json(path: &Path, root: &Path) -> String {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    normalize_document(&mut value, root);
    serde_json::to_string_pretty(&value).unwrap()
}

/// Drop the values that legitimately differ between two runs of the same
/// operation: the clock, the transaction id and the fixture path. Registry
/// generation counters are compared for ordering only.
fn normalize_document(value: &mut Value, root: &Path) {
    match value {
        Value::Object(map) => {
            for key in ["installed_at", "finished_at", "transaction"] {
                map.remove(key);
            }
            for key in ["state_revision", "revision", "generation"] {
                if let Some(field) = map.get_mut(key) {
                    *field = json!("<revision>");
                }
            }
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "backup" | "adoption_backup") {
                    if let Some(text) = child.as_str() {
                        *child = json!(canonical_backup_from_json(text));
                        continue;
                    }
                }
                normalize_document(child, root);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_document(item, root);
            }
        }
        Value::String(text) => {
            *text = text.replace(root.to_string_lossy().as_ref(), "<ROOT>");
        }
        _ => {}
    }
}

/// A receipt stores an absolute backup path, and a copied fixture keeps the
/// path of the root it was copied from, so anchor on the backup directory
/// itself rather than on the root being compared.
fn canonical_backup_from_json(text: &str) -> String {
    const MARKER: &str = "rw_data/scourge/backups/";
    match text.find(MARKER) {
        Some(index) => format!(
            "backups/{}",
            canonical_backup_key(&text[index + MARKER.len()..])
        ),
        None => text.trim_start_matches('/').to_string(),
    }
}

/// `demo/demo-1-1765-42-0/000-file` -> `demo/<TXN>/000-file`. The transaction
/// id embeds the clock and a pid, so only its position is comparable.
fn canonical_backup_key(relative: &str) -> String {
    let parts: Vec<&str> = relative.split('/').filter(|part| !part.is_empty()).collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        _ => {
            let mut out = format!("{}/<TXN>", parts[0]);
            for part in &parts[2..] {
                out.push('/');
                out.push_str(part);
            }
            out
        }
    }
}

/// Directories are compared by presence, including empty ones: a directory the
/// expected state never had is a difference, not scratch. Both the planned
/// directories and the parents `atomic_write` creates implicitly are recorded
/// in `dirs.json`, so recovery can remove exactly the tree the transaction
/// created.
fn dir_drift(want: &Snapshot, got: &Snapshot) -> String {
    let mut out = String::new();
    for key in want.dirs.keys() {
        if !got.dirs.contains_key(key) {
            out.push_str(&format!("\n  dirs[{key}]: missing after recovery"));
        }
    }
    for key in got.dirs.keys() {
        if !want.dirs.contains_key(key) {
            out.push_str(&format!("\n  dirs[{key}]: unexpected after recovery"));
        }
    }
    out
}

fn diff(want: &Snapshot, got: &Snapshot) -> String {
    let mut out = String::new();
    for (label, left, right) in [
        ("files", &want.files, &got.files),
        ("state", &want.state, &got.state),
        ("documents", &want.documents, &got.documents),
        ("micom", &want.micom, &got.micom),
        ("tokens", &want.tokens, &got.tokens),
        ("backups", &want.backups, &got.backups),
    ] {
        for key in left.keys().chain(right.keys()) {
            if left.get(key) != right.get(key) {
                out.push_str(&format!(
                    "\n  {label}[{key}]: want {:?} got {:?}",
                    left.get(key),
                    right.get(key)
                ));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Case driver
// ---------------------------------------------------------------------------

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        let meta = fs::symlink_metadata(entry.path()).unwrap();
        if meta.file_type().is_symlink() {
            let link = fs::read_link(entry.path()).unwrap();
            std::os::unix::fs::symlink(link, &target).unwrap();
        } else if meta.is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(meta.mode() & 0o7777)).unwrap();
        }
    }
}

fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Point the process-wide service seams at this case root. The whole test
/// holds [`env_lock`], so nothing else observes the change.
fn set_case_env(root: &Path) {
    fs::create_dir_all(root.join("service-state")).unwrap();
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());
    std::env::set_var("SCOURGE_FAULT_STATE", root.join("service-state"));
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
}

fn run_child(op: Op, root: &Path, fixture: &Fixture, spec: &str) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            CHILD_TEST,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .env("SCOURGE_FAULT_OP", op.name())
        .env("SCOURGE_FAULT_ROOT", root)
        .env("SCOURGE_FAULT_BUNDLE", &fixture.bundle)
        .env("SCOURGE_FAULT_PACKAGE", &fixture.package)
        .env("SCOURGE_FAULT_LEGACY", &fixture.legacy)
        .env(scourge_core::failpoint::ENV, spec)
        .env("SCOURGE_NO_SYSTEMD", "1")
        .env("SCOURGE_FAULT_STATE", root.join("service-state"))
        .env("SCOURGE_SYSTEMCTL", fake_systemctl())
        .output()
        .unwrap()
}

/// The child half of a case: it must die at the requested point.
#[test]
#[ignore = "child-process driver; the parent starts it with SCOURGE_FAULT_CHILD set"]
fn crash_child_driver() {
    if std::env::var_os(CHILD_ENV).is_none() {
        panic!("{CHILD_ENV} is unset; this driver only runs as a fault child");
    }
    let op = Op::parse(&std::env::var("SCOURGE_FAULT_OP").unwrap());
    let root = PathBuf::from(std::env::var("SCOURGE_FAULT_ROOT").unwrap());
    let fixture = Fixture::from_env();
    eprintln!("fault-child: start {} in {}", op.name(), root.display());
    run_operation(op, &root, &fixture).expect("fault child operation");
    eprintln!("fault-child: finished without crashing");
}

fn run_cases(op: Op) {
    // The service seams are process-wide; one test at a time keeps the cases
    // from observing each other's fake systemctl.
    let _serial = env_lock();
    // Before the fixture runs anything: a MICOM grant change reloads the
    // broker, and that must never reach the host's real systemctl.
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());
    let base = unique(&format!("{}-case", op.name()));
    let fixture = fixture(op, &base);
    let pre_state = snapshot(&fixture.pre);
    // The registry generation is a monotone counter, not old-or-new state:
    // recovery publishes the data it derives, which bumps it on purpose.
    let pre_rev = Paths::for_test(&fixture.pre).registry_rev().unwrap();

    // A natural run produces the post-state the injected crashes are compared
    // against. Without a difference between the two the matrix proves nothing.
    let post_root = base.join("natural-post");
    copy_tree(&fixture.pre, &post_root);
    set_case_env(&post_root);
    run_operation(op, &post_root, &fixture).unwrap_or_else(|error| {
        panic!("natural {} run failed: {error:#}", op.name())
    });
    let post_state = snapshot(&post_root);
    assert!(
        pre_state != post_state,
        "{}: the pre-state and the natural post-state are identical, so no case can prove anything{}",
        op.name(),
        diff(&pre_state, &post_state)
    );

    for point in op.asserted_points() {
        let spec = (*point).to_string();
        let case_root = base.join(format!("{}-{point}", op.name()));
        copy_tree(&fixture.pre, &case_root);
        set_case_env(&case_root);
        let start = std::time::Instant::now();
        let output = run_child(op, &case_root, &fixture, &spec);
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        assert!(
            output.status.signal() == Some(libc::SIGABRT),
            "{} at {spec}: the child did not abort (status {:?})\n{stderr}",
            op.name(),
            output.status
        );
        let fired = format!("{CRASH_MARKER} fired {spec}");
        assert!(
            stderr.contains(&fired),
            "{} at {spec}: the child aborted without reporting the request; the hook did not fire\n{stderr}",
            op.name()
        );
        assert!(
            !stderr.contains("unknown-failpoint"),
            "{} at {spec}: the harness asked for a point the build does not have\n{stderr}",
            op.name()
        );

        // The crashed transaction is the only pending one; remember it before
        // recovery clears the marker. `pending_transaction` reports the
        // transaction directory's full path.
        let paths = Paths::for_test(&case_root);
        let pending = pending_transaction(&paths)
            .unwrap()
            .unwrap_or_else(|| panic!("{} at {spec}: no pending marker after the crash", op.name()));
        let txn = PathBuf::from(&pending)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .expect("a transaction directory name");

        let recovered = Engine::for_test(&paths).recover().unwrap();
        assert_eq!(
            recovered.len(),
            1,
            "{} at {spec}: recovery reported {recovered:?}",
            op.name()
        );
        let got = snapshot(&case_root);
        let want = match op.expected_state(point) {
            Expected::Old => &pre_state,
            Expected::New => &post_state,
        };
        assert_eq!(
            diff(want, &got),
            "",
            "{} at {spec}: recovered to a mixed state, not the {}\n{}",
            op.name(),
            op.expected_state(point).as_str(),
            describe(&case_root)
        );
        assert_eq!(
            dir_drift(want, &got),
            "",
            "{} at {spec}: the recovered directory tree is not the {}",
            op.name(),
            op.expected_state(point).as_str()
        );

        // The commit marker agrees with the state the snapshot shows.
        let marker = paths.receipts().join(format!("{txn}.json"));
        if op != Op::Adopt {
            assert_eq!(
                marker.exists(),
                op.expected_state(point) == Expected::New,
                "{} at {spec}: the commit marker for {txn} disagrees with the recovered state",
                op.name()
            );
        }
        assert!(
            pending_transaction(&paths).unwrap().is_none(),
            "{} at {spec}: recovery left a pending marker",
            op.name()
        );

        // Recovery is idempotent: the second call has nothing to do and does
        // not touch the state again.
        let again = Engine::for_test(&paths).recover().unwrap();
        assert!(
            again.is_empty(),
            "{} at {spec}: a second recovery was not a no-op: {again:?}",
            op.name()
        );
        let twice = snapshot(&case_root);
        assert_eq!(
            diff(&got, &twice),
            "",
            "{} at {spec}: a second recovery changed the state",
            op.name()
        );
        assert!(
            paths.registry_rev().unwrap() >= pre_rev,
            "{} at {spec}: the registry generation went backwards",
            op.name()
        );
        eprintln!(
            "{} at {spec}: {} in {:?}",
            op.name(),
            op.expected_state(point).as_str(),
            start.elapsed()
        );
    }

    // Every point this operation must *not* reach: asking for all of them at
    // once has to leave a clean, complete run.
    let unreachable = op.unreachable_points();
    if !unreachable.is_empty() {
        let spec = unreachable.join(",");
        let case_root = base.join("unreachable");
        copy_tree(&fixture.pre, &case_root);
        set_case_env(&case_root);
        let output = run_child(op, &case_root, &fixture, &spec);
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        assert!(
            output.status.success(),
            "{}: a point claimed unreachable fired or the run failed ({:?})\n{stderr}",
            op.name(),
            output.status
        );
        assert!(
            !stderr.contains(CRASH_MARKER),
            "{}: one of {spec} fired, but the matrix calls it unreachable\n{stderr}",
            op.name()
        );
        assert!(
            stderr.contains("fault-child: finished without crashing"),
            "{}: the unreachable-point run did not reach the end\n{stderr}",
            op.name()
        );
        let paths = Paths::for_test(&case_root);
        assert!(
            pending_transaction(&paths).unwrap().is_none(),
            "{}: an uninterrupted run left a pending marker",
            op.name()
        );
    }
    let _ = fs::remove_dir_all(&base);
}

/// A readable summary of what is left in a case root, for failure messages.
fn describe(root: &Path) -> String {
    let paths = Paths::for_test(root);
    let mut lines = Vec::new();
    for receipt in Installed::all(&paths).unwrap_or_default() {
        lines.push(format!(
            "installed {} {} ({} files, legacy {})",
            receipt.id,
            receipt.version,
            receipt.files.len(),
            receipt.legacy_id
        ));
    }
    let pending = pending_transaction(&paths).unwrap_or_default();
    lines.push(format!("pending: {pending:?}"));
    lines.join("\n  ")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn apply_lands_on_the_pre_or_post_state() {
    run_cases(Op::Apply);
}

#[test]
fn remove_lands_on_the_pre_or_post_state() {
    run_cases(Op::Remove);
}

#[test]
fn replace_lands_on_the_pre_or_post_state() {
    run_cases(Op::Replace);
}

#[test]
fn adoption_lands_on_the_pre_or_post_state() {
    run_cases(Op::Adopt);
}

#[test]
fn directory_creation_lands_on_the_pre_or_post_state() {
    run_cases(Op::Dirs);
}

#[test]
fn non_removable_apply_lands_on_the_pre_or_post_state() {
    run_cases(Op::Bare);
}

/// A committed transaction must do exactly the cleanup the forward path does,
/// or the harness's "post-state" is a state a natural run never produces.
#[test]
fn committed_cleanup_mirrors_the_forward_path() {
    let _serial = env_lock();
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());

    // A removal drops the whole package backup tree, including the backup the
    // install took before it overwrote the owner's file.
    let base = unique("cleanup-remove");
    let remove_fixture = fixture(Op::Remove, &base);
    let install_backups = Paths::for_test(&remove_fixture.pre).backups().join("demo");
    assert!(
        install_backups.is_dir(),
        "the fixture must install over an existing file so an install backup exists"
    );
    let natural = base.join("natural");
    copy_tree(&remove_fixture.pre, &natural);
    set_case_env(&natural);
    run_operation(Op::Remove, &natural, &remove_fixture).unwrap();
    assert!(
        !Paths::for_test(&natural).backups().join("demo").exists(),
        "a natural removal leaves no package backup tree"
    );

    let case_root = base.join("crash");
    copy_tree(&remove_fixture.pre, &case_root);
    set_case_env(&case_root);
    let output = run_child(Op::Remove, &case_root, &remove_fixture, "post-receipt");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    let paths = Paths::for_test(&case_root);
    Engine::for_test(&paths).recover().unwrap();
    assert!(
        !paths.backups().join("demo").exists(),
        "recovery left a package backup tree a natural removal drops"
    );
    assert_eq!(dir_drift(&snapshot(&natural), &snapshot(&case_root)), "");
    let _ = fs::remove_dir_all(&base);

    // An apply that is not retained drops only its own transaction directory;
    // the package's empty backup directory stays, exactly as forward does.
    let base = unique("cleanup-bare");
    let bare_fixture = fixture(Op::Bare, &base);
    let natural = base.join("natural");
    copy_tree(&bare_fixture.pre, &natural);
    set_case_env(&natural);
    run_operation(Op::Bare, &natural, &bare_fixture).unwrap();
    let natural_backups = Paths::for_test(&natural).backups().join("bare");
    assert!(
        natural_backups.is_dir(),
        "a non-retained apply keeps the package backup directory"
    );
    let natural_entries: Vec<_> = fs::read_dir(&natural_backups).unwrap().collect();
    assert!(
        natural_entries.is_empty(),
        "a non-retained apply keeps no transaction backup"
    );

    let case_root = base.join("crash");
    copy_tree(&bare_fixture.pre, &case_root);
    set_case_env(&case_root);
    let output = run_child(Op::Bare, &case_root, &bare_fixture, "post-receipt");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    let paths = Paths::for_test(&case_root);
    Engine::for_test(&paths).recover().unwrap();
    let mut leftover = Vec::new();
    for entry in fs::read_dir(paths.backups().join("bare")).unwrap() {
        leftover.push(entry.unwrap().file_name().to_string_lossy().to_string());
    }
    assert!(
        leftover.is_empty(),
        "recovery left a non-retained transaction backup: {leftover:?}"
    );
    assert_eq!(dir_drift(&snapshot(&natural), &snapshot(&case_root)), "");
    let _ = fs::remove_dir_all(&base);
}

/// The tree a transaction creates — the directory the plan declares and the
/// parents the write creates implicitly — exists while the transaction is open
/// and is gone once recovery rolls it back.
#[test]
fn created_directories_are_removed_by_recovery() {
    let _serial = env_lock();
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());
    let base = unique("dirs");
    let fixture = fixture(Op::Dirs, &base);
    let pre_state = snapshot(&fixture.pre);
    for path in created_dirs_for_fixture() {
        assert!(
            !fixture_path(&fixture.pre, path).exists(),
            "{path} must not exist in the pre-state"
        );
    }

    let case_root = base.join("dirs-crash");
    copy_tree(&fixture.pre, &case_root);
    set_case_env(&case_root);
    let output = run_child(Op::Dirs, &case_root, &fixture, "pre-registry");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    assert!(
        stderr.contains(&format!("{CRASH_MARKER} fired pre-registry")),
        "{stderr}"
    );

    // The crash left the whole tree behind, so the assertion below cannot pass
    // vacuously.
    let paths = Paths::for_test(&case_root);
    for path in created_dirs_for_fixture() {
        assert!(
            fixture_path(&case_root, path).is_dir(),
            "{path} must exist after the crash"
        );
    }

    Engine::for_test(&paths).recover().unwrap();
    let after = snapshot(&case_root);
    assert_eq!(diff(&pre_state, &after), "");
    assert_eq!(dir_drift(&pre_state, &after), "");
    for path in created_dirs_for_fixture() {
        assert!(
            !fixture_path(&case_root, path).exists(),
            "{path} survived the rollback"
        );
    }

    // A committed run keeps the tree: the installed file lives in it.
    let kept = base.join("dirs-committed");
    copy_tree(&fixture.pre, &kept);
    set_case_env(&kept);
    let output = run_child(Op::Dirs, &kept, &fixture, "post-receipt");
    assert_eq!(output.status.signal(), Some(libc::SIGABRT));
    let kept_paths = Paths::for_test(&kept);
    Engine::for_test(&kept_paths).recover().unwrap();
    for path in created_dirs_for_fixture() {
        assert!(
            fixture_path(&kept, path).is_dir(),
            "{path} must survive a committed transaction"
        );
    }
    let _ = fs::remove_dir_all(&base);
}

/// The `:<n>` suffix selects one occurrence and never silently degrades to
/// "the first one".
#[test]
fn occurrence_suffix_selects_the_requested_write() {
    let _serial = env_lock();
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());
    let base = unique("occurrence");
    let mut fixture = fixture(Op::Apply, &base);
    // Two managed files so the second `pre-write` exists.
    let second = "/etc/faults-second.conf";
    let bundle = make_bundle(
        &base.join("bundles"),
        "two-files",
        1,
        &[(APPLY_FILE, b"new-bytes\n"), (second, b"second-bytes\n")],
        |manifest| {
            manifest["files"][0]["prior"] =
                json!({"kind": "sha256", "value": sha256_bytes(APPLY_PRIOR)});
        },
    );
    fixture.bundle = bundle;
    fixture.package = "two-files".into();
    let pre_state = snapshot(&fixture.pre);

    let case_root = base.join("second-write");
    copy_tree(&fixture.pre, &case_root);
    set_case_env(&case_root);
    let output = run_child(Op::Apply, &case_root, &fixture, "pre-write:2");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    assert!(
        stderr.contains(&format!("{CRASH_MARKER} fired pre-write:2")),
        "{stderr}"
    );
    let paths = Paths::for_test(&case_root);
    let first = paths.host(APPLY_FILE).unwrap();
    let second = paths.host(second).unwrap();
    // The first file is on disk already; the second is the write that never
    // happened. Recovery must undo the first and leave no second.
    assert!(first.exists(), "the first write should have landed");
    assert!(!second.exists(), "the second write must not have started");
    Engine::for_test(&paths).recover().unwrap();
    assert_eq!(diff(&pre_state, &snapshot(&case_root)), "");
    assert!(fs::read(&first).unwrap() == APPLY_PRIOR, "first file not restored");
    assert!(!second.exists(), "the second write must still be absent");
    let _ = fs::remove_dir_all(&base);
}

/// Every requested point must be declared: an unknown name aborts with a
/// marker the harness can recognise, instead of being skipped.
#[test]
fn an_unknown_point_is_never_silently_skipped() {
    let _serial = env_lock();
    std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
    std::env::set_var("SCOURGE_SYSTEMCTL", fake_systemctl());
    let base = unique("unknown-point");
    let fixture = fixture(Op::Apply, &base);
    set_case_env(&fixture.pre);
    let output = run_child(Op::Apply, &fixture.pre, &fixture, "pre-write-typo");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{stderr}");
    assert!(
        stderr.contains("unknown-failpoint pre-write-typo"),
        "{stderr}"
    );
    assert!(!stderr.contains(&format!("{CRASH_MARKER} fired")), "{stderr}");
    let _ = fs::remove_dir_all(&base);
}
