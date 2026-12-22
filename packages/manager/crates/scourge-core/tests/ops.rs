// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Operations surface: the audit trail around a transaction and the support
//! bundle's allowlist (WS5, first slice).
//!
//! Run with `cargo test -p scourge-core --test ops`. The two cases that drive
//! an injected audit failure need the fault harness, because the failure has to
//! land *between* the intent and the outcome:
//! `cargo test -p scourge-core --features test-hooks --test ops`.

use scourge_core::audit;
use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::manifest::Bundle;
use scourge_core::state::{Installed, Paths, Receipt};
use scourge_core::support;
use scourge_core::transaction::{build_plan_with, Engine};
use scourge_core::util::sha256_bytes;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

const DESTINATION: &str = "/etc/ops.conf";
const CONTENT: &[u8] = b"seeded by the ops test\n";

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-ops-{prefix}-{}-{}-{}",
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

/// The audit tests share one process: the injected-failure variable and a
/// hand-built fixture both want exclusive use, so every case takes this lock.
fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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

fn make_bundle(root: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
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
    let manifest = json!({
        "schema": 1,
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
    fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    bundle
}

/// A fixture root with a bundle ready to install and a parked vehicle.
fn fixture(tag: &str) -> (PathBuf, Paths, PathBuf) {
    let root = unique(tag);
    let paths = Paths::for_test(&root);
    paths.ensure_dirs().unwrap();
    park(&paths);
    let bundle = make_bundle(&root, "demo", &[(DESTINATION, CONTENT)]);
    (root, paths, bundle)
}

fn apply(paths: &Paths, bundle: &Path) -> anyhow::Result<Receipt> {
    let bundle = Bundle::open(bundle)?;
    let plan = build_plan_with(&bundle, &test_gates(), paths, None, "unsigned", None)?;
    let mut consent = scourge_core::warnings::consent_for(
        &plan.warnings,
        &scourge_core::warnings::acceptance_values(&plan.warnings),
        true,
    )
    .unwrap();
    consent.plan_id = plan.plan_id.clone();
    consent.consent_fp = plan.consent_fp.clone();
    let receipt = Engine::for_test(paths).apply_consented(&plan, &consent)?;
    Installed::load(paths, &plan.id)?.ok_or_else(|| anyhow::anyhow!("receipt missing"))?;
    Ok(receipt)
}

fn trail(paths: &Paths) -> Vec<audit::Event> {
    audit::read(paths, audit::MAX_LIMIT).events
}

#[test]
fn the_intent_precedes_the_effect_and_the_outcome_follows_the_commit() {
    let _lock = env_lock();
    let (_root, paths, bundle) = fixture("order");
    let receipt = apply(&paths, &bundle).expect("apply");
    let events = trail(&paths);
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0].phase, audit::INTENT);
    assert_eq!(events[0].result, audit::PENDING);
    assert_eq!(events[1].phase, audit::OUTCOME);
    assert_eq!(events[1].result, audit::APPLIED);
    assert_eq!(events[0].transaction, receipt.transaction);
    assert_eq!(events[1].transaction, receipt.transaction);
    assert_eq!(events[0].package, "demo");
    assert_eq!(receipt.audit, audit::OK);
    assert!(!audit::status(&paths).degraded());
    // The effect exists, so the intent really did precede it.
    assert_eq!(fs::read(paths.host(DESTINATION).unwrap()).unwrap(), CONTENT);
}

#[test]
fn an_unreadable_trail_is_not_a_fatal_read_and_malformed_lines_are_counted() {
    let _lock = env_lock();
    let (_root, paths, _bundle) = fixture("malformed");
    fs::write(
        paths.audit_events(),
        concat!(
            "{\"time\":1,\"actor\":\"scourge-pkg\",\"operation\":\"apply\",\"package\":\"a\",\"result\":\"applied\"}\n",
            "{not json\n",
            "{\"time\":2,\"actor\":\"scourge-pkg\",\"operation\":\"apply\"}\n",
        ),
    )
    .unwrap();
    let document = audit::report(&paths, audit::DEFAULT_LIMIT);
    assert_eq!(document["valid"], 1);
    assert_eq!(document["skipped"], 2);
    assert_eq!(document["status"], "ok");
}

#[test]
fn the_support_bundle_holds_only_allowlisted_members_and_no_seeded_secret() {
    let _lock = env_lock();
    let (_root, paths, bundle) = fixture("bundle");
    apply(&paths, &bundle).expect("apply");
    // Owner data, a Wi-Fi passphrase, a token, an SSH path and a full log: none
    // of these is a bundle member, and none may reach the archive bytes.
    fs::create_dir_all(paths.data()).unwrap();
    fs::write(paths.data().join("owner.txt"), b"OWNER-PRIVATE-NOTE\n").unwrap();
    fs::write(
        paths.config(),
        br#"{"package_mode":"root","wifi_passphrase":"WIFI-PASSPHRASE-SECRET"}"#,
    )
    .unwrap();
    fs::write(paths.logs().join("scourged.log"), b"TOKEN-SECRET log line\n").unwrap();
    fs::create_dir_all(paths.trust()).unwrap();
    fs::write(paths.trust().join("ssh_key"), b"SSH-PRIVATE-KEY\n").unwrap();
    fs::write(
        paths.audit().join("lock.log"),
        b"lock-owner token=TOKEN-SECRET ssh=/etc/dropbear/dropbear_ed25519_host_key\n",
    )
    .unwrap();

    let out = paths.root.join("bundle.tar.gz");
    let report = support::write(&paths, &out).expect("bundle");
    let names: Vec<&str> = report.entries.iter().map(|(name, _)| name.as_str()).collect();
    for name in &names {
        assert!(support::is_allowlisted(name), "unexpected member {name}");
    }
    assert!(names.contains(&"audit.json"));
    assert!(names.contains(&"ss.txt"));
    assert!(report.bytes > 0);

    // A tarball, and every member name is on the allowlist.
    let listing = std::process::Command::new("tar")
        .args(["-tzf"])
        .arg(&out)
        .output()
        .expect("tar -tzf");
    assert!(listing.status.success(), "{listing:?}");
    let listed = String::from_utf8_lossy(&listing.stdout);
    for line in listed.lines().filter(|line| !line.trim().is_empty()) {
        assert!(support::is_allowlisted(line.trim()), "tar listed {line}");
    }

    let archive = fs::read(&out).unwrap();
    for secret in [
        "OWNER-PRIVATE-NOTE",
        "WIFI-PASSPHRASE-SECRET",
        "TOKEN-SECRET",
        "SSH-PRIVATE-KEY",
        "id_ed25519",
    ] {
        assert!(
            !archive
                .windows(secret.len())
                .any(|window| window == secret.as_bytes()),
            "{secret} reached the bundle"
        );
    }
}

#[test]
fn an_over_cap_bundle_fails_loudly_and_leaves_nothing() {
    let _lock = env_lock();
    let (_root, paths, _bundle) = fixture("cap");
    // The audit report is bounded by its limit, not by file size: 200 events
    // with 64 KiB details is over 8 MiB of allowlisted content.
    let mut text = String::new();
    for index in 0..200 {
        text.push_str(&format!(
            "{{\"time\":{index},\"actor\":\"scourge-pkg\",\"operation\":\"apply\",\"package\":\"demo\",\"result\":\"applied\",\"phase\":\"outcome\",\"transaction\":\"txn-{index}\",\"detail\":\"{}\"}}\n",
            "x".repeat(64 * 1024)
        ));
    }
    fs::write(paths.audit_events(), text).unwrap();
    let out = paths.root.join("bundle.tar.gz");
    let error = support::write(&paths, &out).expect_err("a bundle over the cap must fail");
    assert!(
        format!("{error:#}").contains("8388608-byte cap"),
        "{error:#}"
    );
    assert!(!out.exists(), "a refused bundle left a file behind");
}

#[cfg(all(feature = "test-hooks", debug_assertions))]
mod injected {
    use super::*;

    fn fail_at(spec: &str) {
        std::env::set_var(scourge_core::failpoint::FAIL_ENV, spec);
    }

    fn clear() {
        std::env::remove_var(scourge_core::failpoint::FAIL_ENV);
    }

    #[test]
    fn a_post_commit_audit_failure_keeps_the_commit_and_reports_degraded() {
        let _lock = env_lock();
        let (_root, paths, bundle) = fixture("degraded");
        fail_at("audit-outcome");
        let receipt = apply(&paths, &bundle).expect("the commit must stand");
        clear();
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.audit, audit::DEGRADED);
        assert!(Installed::load(&paths, "demo").unwrap().is_some());
        assert_eq!(fs::read(paths.host(DESTINATION).unwrap()).unwrap(), CONTENT);
        let events = trail(&paths);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].phase, audit::INTENT);
        let status = audit::status(&paths);
        assert!(status.degraded());
        assert_eq!(status.transaction, receipt.transaction);
        // The receipt on disk carries the flag too, so a later reader sees it.
        let last: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
        assert_eq!(last["audit"], audit::DEGRADED);
    }

    #[test]
    fn a_failed_intent_blocks_the_mutation_and_leaves_no_pending_transaction() {
        let _lock = env_lock();
        let (_root, paths, bundle) = fixture("blocked");
        fail_at("audit-intent");
        let error = apply(&paths, &bundle).expect_err("the mutation must not run");
        clear();
        assert!(
            format!("{error:#}").contains("audit intent"),
            "{error:#}"
        );
        assert!(!paths.host(DESTINATION).unwrap().exists());
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
        assert!(scourge_core::transaction::pending_transaction(&paths)
            .unwrap()
            .is_none());
        assert!(trail(&paths).is_empty());
    }
}

#[test]
fn the_owner_data_output_path_is_refused_with_its_reason() {
    let _lock = env_lock();
    let (_root, paths, _bundle) = fixture("refuse-out");
    let out = paths.data().join("support.tar.gz");
    fs::create_dir_all(paths.data()).unwrap();
    let error = support::write(&paths, &out).expect_err("owner data is not a bundle target");
    assert!(format!("{error:#}").contains("excluded"), "{error:#}");
    assert!(!out.exists(), "a refused output path wrote a file");
}
