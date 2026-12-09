// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! No-signing acceptance for phase 1.
//!
//! An unsigned schema-1 bundle must plan and apply with no signing key and no
//! `state/trust` directory: `--allow-unsigned` is the owner's explicit consent,
//! the plan carries the unsigned H1, and the receipt records the trust
//! decision. Signing is deferred (issue #9); this test proves the install path
//! never depends on trust material existing.

use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::manifest::Bundle;
use scourge_core::state::{Installed, Paths, Receipt};
use scourge_core::transaction::{build_plan_with, Engine};
use scourge_core::util::sha256_bytes;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn temp_root(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-unsigned-{prefix}-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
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
            max_payload_file_bytes: 1024,
            max_total_backup_bytes: 4096,
            free_space_margin_bytes: 0,
        },
    }
}

/// A schema-1 bundle with no `manifest.sig`: the phase-1 default shape.
fn unsigned_schema1_bundle(root: &Path, destination: &str) -> PathBuf {
    let bundle = root.join("bundle");
    fs::create_dir_all(bundle.join("payload")).unwrap();
    let data = b"unsigned-payload";
    fs::write(bundle.join("payload/f0"), data).unwrap();
    let hash = sha256_bytes(data);
    let manifest = json!({
        "schema": 1,
        "id": "legacy",
        "version": "1.0.0",
        "class": "app",
        "display_name": "legacy",
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "removable": true,
        "payload": [{"path": "f0", "sha256": hash, "size": data.len()}],
        "files": [{
            "payload": "f0",
            "destination": destination,
            "sha256": hash,
            "size": data.len(),
            "mode": 420,
            "prior": {"kind": "absent"},
        }],
    });
    fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    bundle
}

#[test]
fn unsigned_install_needs_consent_not_a_trust_store() {
    let root = temp_root("plan-apply");
    let paths = Paths::for_test(&root);
    fs::create_dir_all(&paths.root).unwrap();
    fs::write(
        scourge_core::vehicle::vehicle_path(&paths),
        br#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
    let destination = "/etc/unsigned.conf";
    let bundle_dir = unsigned_schema1_bundle(&root, destination);
    let bundle = Bundle::open(&bundle_dir).unwrap();

    // No key material anywhere: the trust directory does not exist.
    assert!(!paths.trust().exists(), "test fixture created a trust store");

    // Without the consent flag the unsigned bundle is refused outright; with it
    // the decision is `unsigned` and no trust path is consulted.
    let refused = bundle.verify_signature(&paths.trust(), false).unwrap_err();
    assert!(
        format!("{refused:#}").contains("--allow-unsigned"),
        "{refused:#}"
    );
    let trust = bundle.verify_signature(&paths.trust(), true).unwrap();
    assert_eq!(trust, "unsigned");
    assert!(!paths.trust().exists(), "verification created a trust store");

    let gates = test_gates();
    let plan = build_plan_with(&bundle, &gates, &paths, None, &trust, None).unwrap();
    let warning = plan
        .warnings
        .iter()
        .find(|w| w.family == "unsigned-bundle")
        .expect("unsigned bundle must carry the H1");
    assert!(warning.h1);
    assert_eq!(plan.trust_decision, "unsigned");

    let mut consent = scourge_core::warnings::consent_for(
        &plan.warnings,
        &scourge_core::warnings::acceptance_values(&plan.warnings),
        true,
    )
    .unwrap();
    consent.plan_id = plan.plan_id.clone();
    consent.consent_fp = plan.consent_fp.clone();
    let receipt = Engine::for_test(&paths)
        .apply_consented(&plan, &consent)
        .unwrap();
    assert_eq!(receipt.status, "ok");
    assert_eq!(receipt.trust, "unsigned");
    assert!(receipt.accepted_warning_ids.contains(&warning.id));
    assert_eq!(
        fs::read(root.join(destination.trim_start_matches('/'))).unwrap(),
        b"unsigned-payload"
    );
    let installed = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(installed.version, "1.0.0");

    // The saved transaction receipt carries the trust decision too.
    let last: Receipt =
        serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
    assert_eq!(last.trust, "unsigned");
    assert_eq!(last.status, "ok");
}
