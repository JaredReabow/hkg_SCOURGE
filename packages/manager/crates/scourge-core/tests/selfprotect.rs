// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS6: manager self-protection at the core boundary.
//!
//! These are the acceptance tests for the single mutation guard: a pending
//! transaction or an unfinished recovery refuses every mutating operation with
//! a stable code, a failed recovery leaves its marker (with the reason) until a
//! verified recovery, and a stale lock owned by a live PID is reported instead
//! of being stolen. Offline only; nothing here is car-validated.

use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::guard;
use scourge_core::manifest::Bundle;
use scourge_core::state::{Installed, Paths};
use scourge_core::transaction::{build_plan, Engine, Plan};
use scourge_core::warnings::Consent;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Destination inside the package's own scope (the allowlist rejects
/// anything else for a package-scope manifest).
const DEMO_DEST: &str = "/app/share/scourge/packages/demo/demo.conf";

fn host(root: &Path) -> PathBuf {
    root.join(DEMO_DEST.trim_start_matches('/'))
}

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-selfprotect-{prefix}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// Fixture root with a parked vehicle and a fixture boot id, so the guard's
/// ownership token is deterministic per test instead of the host's.
fn fixture(prefix: &str, boot: &str) -> (PathBuf, Paths) {
    let root = unique(prefix);
    let bootfile = root.join("proc/sys/kernel/random/boot_id");
    fs::create_dir_all(bootfile.parent().unwrap()).unwrap();
    fs::write(&bootfile, format!("{boot}\n")).unwrap();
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

fn gates() -> Gates {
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
            max_payload_file_bytes: 1024 * 1024,
            max_total_backup_bytes: 1024 * 1024,
            free_space_margin_bytes: 0,
        },
    }
}

fn bundle(root: &Path, id: &str, version: &str, data: &[u8], prior: serde_json::Value) -> PathBuf {
    let dir = root.join(format!("bundle-{id}-{version}"));
    fs::create_dir_all(dir.join("payload")).unwrap();
    fs::write(dir.join("payload/f"), data).unwrap();
    let hash = scourge_core::util::sha256_bytes(data);
    let manifest = json!({
        "schema": 2,
        "id": id,
        "version": version,
        "class": "app",
        "scope": "package",
        "lineage": format!("scourge.{id}"),
        "display_name": id,
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "removable": true,
        "payload": [{"path": "f", "sha256": hash, "size": data.len()}],
        "files": [{
            "payload": "f",
            "destination": DEMO_DEST,
            "sha256": hash,
            "size": data.len(),
            "mode": 420,
            "prior": prior
        }]
    });
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

fn plan(paths: &Paths, dir: &Path, gates: &Gates) -> Plan {
    let bundle = Bundle::open(dir).unwrap();
    let installed = Installed::load(paths, &bundle.manifest.id).unwrap();
    build_plan(&bundle, gates, paths, installed.as_ref()).unwrap()
}

fn consent(plan: &Plan) -> Consent {
    let mut consent = scourge_core::warnings::consent_for(
        &plan.warnings,
        &scourge_core::warnings::acceptance_values(&plan.warnings),
        true,
    )
    .unwrap();
    consent.plan_id = plan.plan_id.clone();
    consent.consent_fp = plan.consent_fp.clone();
    consent
}

fn apply(paths: &Paths, plan: &Plan) -> anyhow::Result<scourge_core::state::Receipt> {
    Engine::for_test(paths).apply_consented(plan, &consent(plan))
}

/// A transaction that crashed after its first effect, with a journal whose
/// backup is gone: recovery cannot verify it.
fn unfinishable_pending(paths: &Paths, txn: &str, destination: &str) {
    let dir = paths.transactions().join(txn);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("pending"), b"pending\n").unwrap();
    guard::begin_pending(paths, &dir, txn, "plan-hash").unwrap();
    let step = json!({
        "seq": 1,
        "destination": destination,
        "backup": paths.backups().join("demo/txn/missing").to_string_lossy(),
        "prior_sha": scourge_core::util::sha256_bytes(b"v1"),
        "installed_sha": scourge_core::util::sha256_bytes(b"v2"),
        "created": false,
        "status": "applied",
    });
    fs::write(dir.join("journal.jsonl"), format!("{step}\n")).unwrap();
}

/// A schema-1 bundle (no lineage/scope) that installs one vendor-path file.
fn schema1_bundle(root: &Path, id: &str, destination: &str, data: &[u8]) -> PathBuf {
    let dir = root.join(format!("bundle1-{id}"));
    fs::create_dir_all(dir.join("payload")).unwrap();
    fs::write(dir.join("payload/f"), data).unwrap();
    let hash = scourge_core::util::sha256_bytes(data);
    let manifest = json!({
        "schema": 1,
        "id": id,
        "version": "1.0.0",
        "class": "app",
        "display_name": id,
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "removable": true,
        "payload": [{"path": "f", "sha256": hash, "size": data.len()}],
        "files": [{
            "payload": "f",
            "destination": destination,
            "sha256": hash,
            "size": data.len(),
            "mode": 420,
            "prior": {"kind": "absent"}
        }]
    });
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn schema1_install_of_a_vendor_path_still_applies() {
    let (root, paths) = fixture("schema1-ok", "boot-a");
    let gates = gates();
    let destination = "/usr/bin/demo-helper";
    let dir = schema1_bundle(&root, "demo1", destination, b"v1");
    let plan = plan(&paths, &dir, &gates);
    apply(&paths, &plan).unwrap();
    let written = root.join(destination.trim_start_matches('/'));
    assert_eq!(fs::read_to_string(&written).unwrap(), "v1");
    let receipt = Installed::load(&paths, "demo1").unwrap().unwrap();
    assert!(receipt.files.iter().any(|f| f.destination == destination));
}

#[test]
fn schema2_install_of_a_package_payload_still_applies() {
    let (root, paths) = fixture("schema2-ok", "boot-a");
    let gates = gates();
    let dir = bundle(&root, "demo", "1.0.0", b"v1", json!({"kind": "absent"}));
    let plan = plan(&paths, &dir, &gates);
    apply(&paths, &plan).unwrap();
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v1");
    let receipt = Installed::load(&paths, "demo").unwrap().unwrap();
    assert!(receipt.files.iter().any(|f| f.destination == DEMO_DEST));
    // The manager trees the reservations cover were not touched.
    assert!(!root.join("app/share/scourge/bin").exists());
    assert!(!root.join("rw_data/scourge/micom").exists());
}

#[test]
fn removal_refuses_a_receipt_that_names_a_manager_drop_in() {
    let (root, paths) = fixture("reserved-remove", "boot-a");
    // A receipt written before the reservation: systemd 225 reads this
    // /usr/lib drop-in, and /usr is on the destination allowlist.
    let destination = "/usr/lib/systemd/system/scourged.service.d/10-override.conf";
    let host = root.join(destination.trim_start_matches('/'));
    fs::create_dir_all(host.parent().unwrap()).unwrap();
    fs::write(&host, b"override").unwrap();
    let receipt = json!({
        "id": "demo",
        "version": "1.0.0",
        "display_name": "Demo",
        "provenance": "legacy-adopted",
        "removable": true,
        "files": [{
            "destination": destination,
            "sha256": scourge_core::util::sha256_bytes(b"override")
        }]
    });
    fs::write(
        paths.installed().join("demo.json"),
        serde_json::to_vec_pretty(&receipt).unwrap(),
    )
    .unwrap();
    let error = Engine::for_test(&paths).remove("demo").unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("manager territory"), "{text}");
    assert!(host.exists(), "removal must not touch a reserved unit drop-in");
    assert!(Installed::load(&paths, "demo").unwrap().is_some());
}

#[test]
fn concurrent_apply_is_refused_and_mutates_nothing() {
    let (root, paths) = fixture("concurrent", "boot-a");
    let gates = gates();
    let dir = bundle(&root, "demo", "1.0.0", b"v1", json!({"kind": "absent"}));
    let plan = plan(&paths, &dir, &gates);
    // Another holder (a second descriptor in this process is enough: `flock`
    // treats descriptors independently) must be reported, never stolen.
    let held = guard::MutationGuard::acquire(&paths, "apply").unwrap();
    let error = apply(&paths, &plan).unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("another SCOURGE transaction is already running"),
        "{text}"
    );
    assert!(text.contains("not stolen"), "{text}");
    assert!(!host(&root).exists(), "a refusal must not mutate");
    drop(held);
    // The same plan applies once the guard is free.
    apply(&paths, &plan).unwrap();
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v1");
}

#[test]
fn pending_transaction_blocks_apply_remove_switch_and_states_the_repair() {
    let (root, paths) = fixture("pending", "boot-a");
    let gates = gates();
    let v1 = bundle(&root, "demo", "1.0.0", b"v1", json!({"kind": "absent"}));
    let first = plan(&paths, &v1, &gates);
    apply(&paths, &first).unwrap();
    unfinishable_pending(&paths, "demo-1700-1", DEMO_DEST);
    let record = guard::pending_record(&paths.transactions().join("demo-1700-1"))
        .expect("the pending record must name its boot");
    assert_eq!(record.boot_id, "boot-a");
    assert_eq!(record.txn_id, "demo-1700-1");
    assert_eq!(record.plan_hash, "plan-hash");

    // Apply, remove and switch are all refused by the same guard.
    let v2 = bundle(&root, "demo", "2.0.0", b"v2", json!({"kind": "installed"}));
    let switch = plan(&paths, &v2, &gates);
    for error in [
        apply(&paths, &switch).unwrap_err(),
        Engine::for_test(&paths).remove("demo").unwrap_err(),
    ] {
        assert_eq!(
            guard::refusal_of(&error),
            Some(guard::Refusal::TransactionPending)
        );
        assert_eq!(guard::exit_code_of(&error), Some(17));
        let text = format!("{error:#}");
        assert!(text.contains("transaction-pending"), "{text}");
        assert!(text.contains("must be recovered before"), "{text}");
        assert!(text.contains("scourge-pkg recover"), "{text}");
    }
    // Adoption is refused before it even reads the catalog.
    let adopt = scourge_core::adopt::adopt(&paths, "legacy", true).unwrap_err();
    assert_eq!(
        guard::refusal_of(&adopt),
        Some(guard::Refusal::TransactionPending)
    );
    // Operations that do not exist as lanes yet are covered by the guard API
    // they will use, so no future lane can skip it silently.
    for operation in [
        "config",
        "layout-rebuild",
        "service-control",
        "job-accept",
        "job-execute",
        "source-switch",
        "transfer",
    ] {
        let error = guard::MutationGuard::acquire(&paths, operation).unwrap_err();
        assert_eq!(
            guard::refusal_of(&error),
            Some(guard::Refusal::TransactionPending),
            "{operation}"
        );
    }
    // Nothing changed on disk, and the installed receipt is untouched.
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v1");
    assert_eq!(Installed::load(&paths, "demo").unwrap().unwrap().version, "1.0.0");
}

#[test]
fn failed_recovery_blocks_every_mutator_and_keeps_its_reason() {
    let (root, paths) = fixture("failed-recovery", "boot-a");
    let gates = gates();
    let v1 = bundle(&root, "demo", "1.0.0", b"v1", json!({"kind": "absent"}));
    apply(&paths, &plan(&paths, &v1, &gates)).unwrap();
    unfinishable_pending(&paths, "demo-1701-1", DEMO_DEST);

    let error = Engine::for_test(&paths).recover().unwrap_err();
    assert!(format!("{error:#}").contains("backup"), "{error:#}");
    let marker_path = paths.recovery_marker();
    assert!(marker_path.exists(), "a failed recovery must leave recovery.marker");
    let marker = guard::RecoveryMarker::load(&paths).expect("marker must be readable");
    assert_eq!(marker.attempts, 1);
    assert!(marker.reason.contains("backup"), "{}", marker.reason);

    // install/remove/switch are all refused with the stable code and reason.
    let v2 = bundle(&root, "demo", "2.0.0", b"v2", json!({"kind": "installed"}));
    let switch = plan(&paths, &v2, &gates);
    for error in [
        apply(&paths, &switch).unwrap_err(),
        Engine::for_test(&paths).remove("demo").unwrap_err(),
        scourge_core::adopt::adopt(&paths, "legacy", true).unwrap_err(),
    ] {
        assert_eq!(
            guard::refusal_of(&error),
            Some(guard::Refusal::RecoveryRequired)
        );
        assert_eq!(guard::exit_code_of(&error), Some(18));
        let text = format!("{error:#}");
        assert!(text.contains("recovery-required"), "{text}");
        assert!(text.contains("backup"), "the reason must be listed: {text}");
        assert!(text.contains("demo-1701-1"), "the transaction must be named: {text}");
        assert!(text.contains("scourge-pkg recover"), "{text}");
    }
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v1");
    assert_eq!(Installed::load(&paths, "demo").unwrap().unwrap().version, "1.0.0");
    assert!(guard::MutationGuard::acquire_recovery(&paths).is_ok());
    // The marker is not auto-deleted by a later, unrelated start-up read.
    assert!(paths.recovery_marker().exists());
}

#[test]
fn verified_recovery_clears_the_marker_and_unblocks_mutations() {
    // Recovery reloads the broker; never let that reach the host.
    let _seam = NoSystemd::set();
    let (root, paths) = fixture("recovery-ok", "boot-a");
    let gates = gates();
    let v1 = bundle(&root, "demo", "1.0.0", b"v1", json!({"kind": "absent"}));
    apply(&paths, &plan(&paths, &v1, &gates)).unwrap();
    // A real crash window: pending marker, journal, intents not yet applied,
    // no completion. Recovery restores the journaled prior state.
    let txn = paths.transactions().join("demo-1702-1");
    fs::create_dir_all(&txn).unwrap();
    fs::write(txn.join("pending"), b"pending\n").unwrap();
    guard::begin_pending(&paths, &txn, "demo-1702-1", "plan-hash").unwrap();
    fs::write(host(&root), b"v2").unwrap();
    let backup = paths.backups().join("demo/demo-1702-1/000-demo.conf");
    fs::create_dir_all(backup.parent().unwrap()).unwrap();
    fs::write(&backup, b"v1").unwrap();
    let step = json!({
        "seq": 1,
        "destination": DEMO_DEST,
        "backup": backup.to_string_lossy(),
        "prior_sha": scourge_core::util::sha256_bytes(b"v1"),
        "installed_sha": scourge_core::util::sha256_bytes(b"v2"),
        "created": false,
        "status": "applied",
    });
    fs::write(txn.join("journal.jsonl"), format!("{step}\n")).unwrap();

    let out = Engine::for_test(&paths).recover().unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        !paths.recovery_marker().exists(),
        "only a verified recovery clears the marker"
    );
    assert!(!txn.join("pending").exists());
    assert!(!txn.join("pending.lock").exists(), "the ownership record goes with the marker");
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v1");
    // Mutations are accepted again, and this transaction leaves no pending
    // record behind either.
    let v2 = bundle(&root, "demo", "2.0.0", b"v2", json!({"kind": "installed"}));
    apply(&paths, &plan(&paths, &v2, &gates)).unwrap();
    assert_eq!(fs::read_to_string(host(&root)).unwrap(), "v2");
    assert!(scourge_core::transaction::pending_transaction(&paths)
        .unwrap()
        .is_none());
}

#[test]
fn a_stale_lock_owned_by_a_live_pid_is_reported_not_stolen() {
    let (_root, paths) = fixture("stale", "boot-a");
    // A crashed holder in a previous boot; its PID is live again now (PID
    // reuse). The flock is free, so the lock is taken - but the record is
    // reported and the boot id, not the PID, decides ownership.
    let previous = guard::LockOwner {
        pid: std::process::id(),
        boot_id: "boot-previous".into(),
        started_at: 1234,
        operation: "apply".into(),
    };
    scourge_core::util::atomic_write(
        &guard::owner_path(&paths),
        &serde_json::to_vec_pretty(&previous).unwrap(),
        0o600,
        0,
        0,
        None,
    )
    .unwrap();
    let guard = guard::MutationGuard::acquire(&paths, "remove").unwrap();
    let stale = guard.stale_owner().expect("a stale owner must be reported");
    assert_eq!(stale.pid, std::process::id());
    assert!(stale.pid_is_live());
    assert_eq!(stale.boot_id, "boot-previous");
    assert_eq!(guard::lock_owner(&paths).unwrap().boot_id, "boot-a");
    let audit = fs::read_to_string(paths.audit().join("lock.log")).unwrap();
    assert!(audit.contains("boot-previous"), "{audit}");
    assert!(audit.contains("same_boot=false"), "{audit}");
    drop(guard);
}

#[test]
fn a_held_lock_names_its_live_holder_and_is_never_stolen() {
    let (_root, paths) = fixture("held", "boot-a");
    let _held = scourge_core::util::exclusive_lock(&paths.lock()).unwrap();
    let owner = guard::LockOwner::current("apply", &paths.boot_id());
    scourge_core::util::atomic_write(
        &guard::owner_path(&paths),
        &serde_json::to_vec_pretty(&owner).unwrap(),
        0o600,
        0,
        0,
        None,
    )
    .unwrap();
    let error = guard::MutationGuard::acquire(&paths, "remove").unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("another SCOURGE transaction is already running"), "{text}");
    assert!(text.contains(&format!("pid={}", std::process::id())), "{text}");
    assert!(text.contains("(pid live)"), "{text}");
    assert!(text.contains("not stolen"), "{text}");
    // Recovery is not exempt from the lock: the holder must finish first.
    let recovery = guard::MutationGuard::acquire_recovery(&paths).unwrap_err();
    assert!(format!("{recovery:#}").contains("another SCOURGE"), "{recovery:#}");
}
