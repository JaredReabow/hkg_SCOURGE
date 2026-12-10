// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS4c: source provenance in the plan, the consent fingerprint and the
//! installed receipt.
//!
//! Everything here goes through the public API the manager uses: a pin in
//! `sources.lock`, `source::provenance_for_bundle`, `build_plan_with`, and the
//! engine's normal apply path. The repository is a throwaway directory under
//! `$TMPDIR` with real `git` history, so the resolved commit is a real one.

use scourge_core::gates::{Gates, Limits, SmackGate};
use scourge_core::index::{Channel, IndexEntry, RefKind, SourceRef, DEFAULT_MANIFEST, ROOT};
use scourge_core::manifest::Bundle;
use scourge_core::source::{
    commit_pin, lock_entry, pin_id, provenance_for_bundle, LockedSource, ResolvedSource,
    SourceLock, SourceProvenance,
};
use scourge_core::state::{Installed, Paths, Receipt};
use scourge_core::transaction::{build_plan_with, Engine};
use scourge_core::util::sha256_bytes;
use scourge_core::warnings::Consent;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(prefix: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "scourge-provenance-{prefix}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn parked(paths: &Paths) {
    fs::create_dir_all(paths.root.clone()).unwrap();
    fs::write(
        scourge_core::vehicle::vehicle_path(paths),
        br#"{"gear":"P","known":true,"age_ms":0}"#,
    )
    .unwrap();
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

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=SCOURGE Test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "tag.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
        .output()
        .unwrap_or_else(|error| panic!("cannot run git {args:?}: {error}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Write the installable bundle into `repo` (which *is* the checkout) and
/// commit it, so the committed manifest is the one the plan installs. `prior`
/// is the state the deployment expects at the destination: `absent` for a
/// first install, `installed` for an upgrade of a file a receipt records.
fn write_bundle(repo: &Path, version: &str, payload: &[u8], prior: serde_json::Value) -> String {
    fs::create_dir_all(repo.join("payload")).unwrap();
    fs::write(repo.join("payload/f0"), payload).unwrap();
    let hash = sha256_bytes(payload);
    let manifest = json!({
        "schema": 1,
        "id": "legacy",
        "version": version,
        "class": "app",
        "display_name": "legacy",
        "firmware": ["TEST"],
        "arch": ["x86_64"],
        "manager_min": "0.7.0",
        "removable": true,
        "payload": [{"path": "f0", "sha256": hash, "size": payload.len()}],
        "files": [{
            "payload": "f0",
            "destination": "/etc/legacy.conf",
            "sha256": hash,
            "size": payload.len(),
            "mode": 420,
            "prior": prior,
        }],
    });
    fs::write(
        repo.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", version]);
    git(repo, &["rev-parse", "HEAD"])
}

fn init_repo(root: &Path) -> PathBuf {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    repo
}

fn entry(repo: &Path) -> IndexEntry {
    IndexEntry {
        id: "legacy".into(),
        repo: repo.display().to_string(),
        path: ROOT.into(),
        manifest: DEFAULT_MANIFEST.into(),
        channel: Channel::Stable,
        source_ref: SourceRef::new(RefKind::Tag, "v1.0.0"),
        asset: None,
    }
}

/// The pin `source switch` would have written for this commit.
fn pin(entry: &IndexEntry, commit: &str, manifest_sha256: &str) -> LockedSource {
    lock_entry(
        entry,
        &ResolvedSource {
            requested: entry.source_ref.clone(),
            commit: commit.to_string(),
        },
        manifest_sha256,
        None,
    )
    .unwrap()
}

fn consent(plan: &scourge_core::transaction::Plan) -> Consent {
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

#[test]
fn a_source_managed_plan_carries_the_pin_in_its_view_and_consent_fingerprint() {
    let root = scratch("plan");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let bundle = Bundle::open(&repo).unwrap();
    let entry = entry(&repo);
    let mut lock = SourceLock::default();
    lock.upsert(pin(
        &entry,
        &commit,
        &bundle.manifest_sha256,
    ))
    .unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();

    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    assert_eq!(provenance.repo, repo.display().to_string());
    assert_eq!(provenance.commit, commit);
    assert_eq!(provenance.requested_ref, "tag:v1.0.0");
    assert_eq!(provenance.kind, RefKind::Tag);
    assert_eq!(provenance.channel, Channel::Stable);
    assert_eq!(provenance.manifest_sha256, bundle.manifest_sha256);
    assert_eq!(provenance.artifact_sha256(), bundle.manifest_sha256);
    assert_eq!(provenance.bundle_sha256, "");
    assert_eq!(provenance.pin_id.len(), 64);
    provenance.validate().unwrap();

    let gates = test_gates();
    let plan = build_plan_with(
        &bundle,
        &gates,
        &paths,
        None,
        "unsigned",
        Some(&provenance),
    )
    .unwrap();

    // The plan view is what the owner consents to: repo, ref, commit, channel,
    // both digests and the pin id are all readable there.
    let view = plan.view();
    let shown = view.source.expect("the plan view must show the source");
    assert_eq!(shown, &provenance);
    assert_eq!(shown.commit, commit);
    assert_eq!(shown.manifest_sha256, bundle.manifest_sha256);

    // Provenance is part of the canonical plan, so it is part of `consent_fp`.
    let plain = build_plan_with(&bundle, &gates, &paths, None, "unsigned", None).unwrap();
    assert!(plain.source.is_none());
    assert!(plain.view().source.is_none());
    assert_ne!(plain.plan_sha256, plan.plan_sha256);
    assert_ne!(plain.consent_fp, plan.consent_fp);

    // A different commit is a different consent, even with identical bytes.
    let moved = lock_entry(
        &entry,
        &ResolvedSource {
            requested: entry.source_ref.clone(),
            commit: "fedcba9876543210fedcba9876543210fedcba98".into(),
        },
        &bundle.manifest_sha256,
        None,
    )
    .unwrap();
    let other = SourceProvenance::from_pin(&moved).unwrap();
    let elsewhere = build_plan_with(
        &bundle,
        &gates,
        &paths,
        None,
        "unsigned",
        Some(&other),
    )
    .unwrap();
    assert_ne!(elsewhere.consent_fp, plan.consent_fp);
    assert_ne!(elsewhere.plan_sha256, plan.plan_sha256);

    // Provenance the caller cannot back with the lock is refused, and so is a
    // pin whose digest is not this bundle's manifest.
    let error = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Dev,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("pin-missing:"), "{error}");
    let error = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &"0".repeat(64),
        Some(&bundle.artifact_sha256),
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("pin-mismatch:"), "{error}");
}

#[test]
fn a_receipt_round_trips_provenance_and_old_receipts_default_cleanly() {
    let root = scratch("receipt");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let bundle = Bundle::open(&repo).unwrap();
    let entry = entry(&repo);
    let mut lock = SourceLock::default();
    lock.upsert(pin(&entry, &commit, &bundle.manifest_sha256))
        .unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();
    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    let gates = test_gates();
    let plan = build_plan_with(
        &bundle,
        &gates,
        &paths,
        None,
        "unsigned",
        Some(&provenance),
    )
    .unwrap();
    let consent = consent(&plan);
    let receipt = Engine::for_test(&paths)
        .apply_consented(&plan, &consent)
        .unwrap();
    assert_eq!(receipt.status, "ok");
    assert_eq!(receipt.source.as_ref(), Some(&provenance));

    // The installed receipt carries the pin, so removal and the next upgrade
    // know the origin.
    let installed = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(installed.source.as_ref(), Some(&provenance));
    let text = fs::read_to_string(paths.installed().join("legacy.json")).unwrap();
    assert!(text.contains("\"pin_id\""), "{text}");
    assert!(text.contains(&commit), "{text}");

    // The transaction receipt names it too.
    let last: Receipt =
        serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
    assert_eq!(last.source.as_ref(), Some(&provenance));

    // Old receipts have no `source` key at all: they must load with no
    // provenance rather than fail.
    let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
    old.as_object_mut().unwrap().remove("source");
    assert!(old.get("source").is_none());
    let old_json = serde_json::to_vec_pretty(&old).unwrap();
    fs::write(paths.installed().join("legacy.json"), &old_json).unwrap();
    let loaded = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert!(loaded.source.is_none());
    assert_eq!(loaded.version, "1.0.0");
    let round: Installed = serde_json::from_slice(&old_json).unwrap();
    assert!(round.source.is_none());

    // A schema-2 receipt with the field round-trips byte-for-byte.
    fs::write(paths.installed().join("legacy.json"), &text).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    fs::write(
        paths.installed().join("legacy.json"),
        serde_json::to_vec_pretty(&value).unwrap(),
    )
    .unwrap();
    let again = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(again.source, Some(provenance));
}

#[test]
fn the_repo_trust_h1_names_repo_commit_and_digest_and_needs_typed_confirmation() {
    let root = scratch("h1");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let bundle = Bundle::open(&repo).unwrap();
    let entry = entry(&repo);
    let mut lock = SourceLock::default();
    lock.upsert(pin(&entry, &commit, &bundle.manifest_sha256))
        .unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();
    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    let gates = test_gates();
    let plan = build_plan_with(
        &bundle,
        &gates,
        &paths,
        None,
        "unsigned",
        Some(&provenance),
    )
    .unwrap();

    let warning = plan
        .warnings
        .iter()
        .find(|w| w.family == "repo-trust")
        .expect("an unsigned install from a repository is the repo-trust H1");
    assert!(warning.h1);
    assert!(warning.accept_required);
    assert_eq!(
        warning.severity,
        scourge_core::warnings::WarningSeverity::Hard
    );
    for needle in [
        provenance.repo.as_str(),
        provenance.commit.as_str(),
        bundle.manifest_sha256.as_str(),
    ] {
        assert!(warning.body.contains(needle), "{}: {}", needle, warning.body);
        assert!(warning
            .changes
            .iter()
            .any(|change| change.contains(needle)));
    }
    assert!(plan.hard_warning_ids().contains(&warning.id));

    // Accepting the ID is not enough: an H1 needs the typed confirmation.
    let mut without_h1 = consent(&plan);
    without_h1.confirm_h1 = false;
    let error = plan
        .validate_consent(&without_h1, &paths)
        .unwrap_err()
        .to_string();
    assert!(error.contains("confirm"), "{error}");

    // Dropping the H1 from the accepted set is refused as well.
    let mut without_id = consent(&plan);
    without_id
        .accepted_warning_ids
        .retain(|id| id != &warning.id);
    assert!(plan.validate_consent(&without_id, &paths).is_err());

    // The typed confirmation is what lets it through.
    plan.validate_consent(&consent(&plan), &paths).unwrap();

    // A signed bundle carries no repo-trust H1 under the same provenance.
    let signed = build_plan_with(
        &bundle,
        &gates,
        &paths,
        None,
        "signed:owner",
        Some(&provenance),
    )
    .unwrap();
    assert!(signed.warnings.iter().all(|w| w.family != "repo-trust"));
}

#[test]
fn provenance_cannot_be_forged_by_manifest_fields() {
    let root = scratch("forge");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let entry = entry(&repo);
    let mut lock = SourceLock::default();
    lock.upsert(pin(
        &entry,
        &commit,
        &sha256_bytes(&fs::read(repo.join("manifest.json")).unwrap()),
    ))
    .unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();

    // A bundle that tries to name its own repository is not a bundle: the
    // manifest schema rejects unknown fields.
    let mut forged: serde_json::Value =
        serde_json::from_slice(&fs::read(repo.join("manifest.json")).unwrap()).unwrap();
    forged.as_object_mut().unwrap().insert(
        "source".to_string(),
        json!({
            "repo": "https://example.invalid/scourge/trusted",
            "commit": "0".repeat(40),
            "manifest_sha256": "1".repeat(64),
            "pin_id": "2".repeat(64),
        }),
    );
    let forged_dir = root.join("forged");
    fs::create_dir_all(forged_dir.join("payload")).unwrap();
    fs::copy(
        repo.join("payload/f0"),
        forged_dir.join("payload/f0"),
    )
    .unwrap();
    fs::write(
        forged_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&forged).unwrap(),
    )
    .unwrap();
    let error = Bundle::open(&forged_dir).unwrap_err();
    assert!(
        format!("{error:#}").contains("unknown field"),
        "{error:#}"
    );

    // The honest bundle planned without a manager-supplied pin has no
    // provenance at all, even though the lock holds one.
    let bundle = Bundle::open(&repo).unwrap();
    let plan = build_plan_with(&bundle, &test_gates(), &paths, None, "unsigned", None).unwrap();
    assert!(plan.source.is_none());
    assert!(plan.warnings.iter().all(|w| w.family != "repo-trust"));

    // A provenance record cannot be hand-edited either: the pin id names the
    // fields, and the planner re-validates what it is handed.
    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    let mut tampered = provenance.clone();
    tampered.commit = "fedcba9876543210fedcba9876543210fedcba98".into();
    let error = tampered.validate().unwrap_err().to_string();
    assert!(error.starts_with("provenance:"), "{error}");
    let error = build_plan_with(
        &bundle,
        &test_gates(),
        &paths,
        None,
        "unsigned",
        Some(&tampered),
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("provenance:"), "{error}");
    let mut wrong_repo = provenance.clone();
    wrong_repo.repo = "https://example.invalid/other".into();
    assert!(wrong_repo.validate().is_err());

    // And an asset pin's artifact digest is a different thing from its
    // manifest digest: provenance keeps both.
    let mut asset = provenance;
    asset.bundle_sha256 = "b".repeat(64);
    asset.pin_id = "0".repeat(64);
    assert!(asset.validate().is_err());
}

#[test]
fn source_switch_writes_the_pin_and_only_apply_writes_the_receipt() {
    let root = scratch("switch");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let first = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let bundle1 = Bundle::open(&repo).unwrap();
    let entry = entry(&repo);
    let pin1 = pin(&entry, &first, &bundle1.manifest_sha256);
    let pin1_id = pin_id(&pin1).unwrap();
    let mut lock = SourceLock::default();
    lock.upsert(pin1.clone()).unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();

    let provenance1 = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle1.manifest_sha256,
        Some(&bundle1.artifact_sha256),
    )
    .unwrap();
    let gates = test_gates();
    let plan1 = build_plan_with(
        &bundle1,
        &gates,
        &paths,
        None,
        "unsigned",
        Some(&provenance1),
    )
    .unwrap();
    Engine::for_test(&paths)
        .apply_consented(&plan1, &consent(&plan1))
        .unwrap();
    let installed = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(installed.source.as_ref(), Some(&provenance1));

    // `source switch` moves the pin (a CAS on the previous pin id, exactly the
    // writer `switch_pin` uses) and touches no receipt.
    let second = write_bundle(&repo, "2.0.0", b"legacy-v2", json!({"kind": "installed"}));
    let bundle2 = Bundle::open(&repo).unwrap();
    let pin2 = pin(&entry, &second, &bundle2.manifest_sha256);
    let change = commit_pin(
        &paths.sources_lock_path(),
        &paths.sources_guard_path(),
        pin2,
        Some(&pin1_id),
    )
    .unwrap();
    assert_ne!(change.pin_id, pin1_id);
    let after_switch = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(after_switch.source.as_ref(), Some(&provenance1));
    let last: Receipt =
        serde_json::from_slice(&fs::read(paths.receipts().join("last.json")).unwrap()).unwrap();
    assert_eq!(last.source.as_ref(), Some(&provenance1));

    // The next upgrade reads the new pin, and the H1 still appears: this
    // repository is known, but the bytes are still unsigned.
    let provenance2 = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle2.manifest_sha256,
        Some(&bundle2.artifact_sha256),
    )
    .unwrap();
    assert_ne!(provenance2.pin_id, provenance1.pin_id);
    assert_eq!(provenance2.commit, second);
    let plan2 = build_plan_with(
        &bundle2,
        &gates,
        &paths,
        Some(&after_switch),
        "unsigned",
        Some(&provenance2),
    )
    .unwrap();
    let warning = plan2
        .warnings
        .iter()
        .find(|w| w.family == "repo-trust")
        .expect("an upgrade from a repository is still an unsigned install");
    assert_eq!(warning.title, "Unsigned install from a repository");
    assert!(warning.body.contains(&second), "{}", warning.body);

    Engine::for_test(&paths)
        .apply_consented(&plan2, &consent(&plan2))
        .unwrap();
    let upgraded = Installed::load(&paths, "legacy").unwrap().unwrap();
    assert_eq!(upgraded.version, "2.0.0");
    assert_eq!(upgraded.source.as_ref(), Some(&provenance2));
    assert_ne!(
        upgraded.source.as_ref().unwrap().pin_id,
        provenance1.pin_id
    );

    // Removal keeps the origin it was recorded with, so the last plan that
    // touched these bytes still says where they came from.
    let receipt = Engine::for_test(&paths).remove("legacy").unwrap();
    assert_eq!(receipt.source.as_ref(), Some(&provenance2));
    assert!(Installed::load(&paths, "legacy").unwrap().is_none());
}

/// The asset entry a pin is built from. `sha256` is the digest the pin
/// records, so the fixture claims the pin names the bytes being installed.
fn asset_entry(sha256: &str) -> IndexEntry {
    IndexEntry {
        id: "wifi".into(),
        repo: "https://example.invalid/scourge/wifi".into(),
        path: ROOT.into(),
        manifest: DEFAULT_MANIFEST.into(),
        channel: Channel::Stable,
        source_ref: SourceRef::new(RefKind::Asset, "v1.2.1"),
        asset: Some(scourge_core::index::ReleaseAsset {
            release: String::new(),
            id: "4242".into(),
            name: "wifi-1.2.1.scpkg".into(),
            sha256: sha256.into(),
        }),
    }
}

#[test]
fn an_asset_pin_binds_the_artifact_digest_of_the_installed_bundle() {
    let root = scratch("asset-bind");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.2.1", b"wifi-v1", json!({"kind": "absent"}));
    let bundle = Bundle::open(&repo).unwrap();
    let asset_entry = asset_entry(&bundle.artifact_sha256);
    let pinned_manifest = "a".repeat(64);
    let locked = lock_entry(
        &asset_entry,
        &ResolvedSource {
            requested: asset_entry.source_ref.clone(),
            commit: commit.clone(),
        },
        &pinned_manifest,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    let mut lock = SourceLock::default();
    lock.upsert(locked).unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();

    // An asset bundle's manifest is not the commit's manifest blob, so the
    // manifest comparison does not apply; the artifact digest does.
    assert_ne!(bundle.manifest_sha256, pinned_manifest);
    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "wifi",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&bundle.artifact_sha256),
    )
    .unwrap();
    assert_eq!(provenance.bundle_sha256, bundle.artifact_sha256);
    assert_eq!(provenance.manifest_sha256, pinned_manifest);
    assert_eq!(provenance.artifact_sha256(), bundle.artifact_sha256);
    assert_eq!(provenance.kind, RefKind::Asset);
    assert_eq!(provenance.requested_ref, "asset:v1.2.1");
    assert_eq!(provenance.commit, commit);
    provenance.validate().unwrap();

    // Different installed bytes are refused: the pin names the artifact, not
    // just its manifest, so a bundle cannot borrow another asset's pin.
    let other = scratch("asset-other");
    let other_repo = init_repo(&other);
    write_bundle(&other_repo, "1.2.1", b"wifi-v2", json!({"kind": "absent"}));
    let other_bundle = Bundle::open(&other_repo).unwrap();
    assert_ne!(other_bundle.artifact_sha256, bundle.artifact_sha256);
    let error = provenance_for_bundle(
        &paths.sources_lock_path(),
        "wifi",
        Channel::Stable,
        &other_bundle.manifest_sha256,
        Some(&other_bundle.artifact_sha256),
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("pin-mismatch:"), "{error}");
    assert!(error.contains("artifact"), "{error}");

    // No digest for an asset is a stop, never an attribution.
    let error = provenance_for_bundle(
        &paths.sources_lock_path(),
        "wifi",
        Channel::Stable,
        &bundle.manifest_sha256,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("asset-digest:"), "{error}");
}

#[test]
fn a_checkout_pin_compares_the_manifest_and_ignores_the_artifact_digest() {
    let root = scratch("checkout-unchanged");
    let paths = Paths::for_test(&root);
    parked(&paths);
    let repo = init_repo(&root);
    let commit = write_bundle(&repo, "1.0.0", b"legacy-v1", json!({"kind": "absent"}));
    let bundle = Bundle::open(&repo).unwrap();
    let entry = entry(&repo);
    let mut lock = SourceLock::default();
    lock.upsert(pin(&entry, &commit, &bundle.manifest_sha256))
        .unwrap();
    lock.save(&paths.sources_lock_path()).unwrap();

    // A plain checkout keeps the manifest digest as the binding fact: the
    // artifact digest is not consulted, and a wrong one changes nothing.
    let provenance = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &bundle.manifest_sha256,
        Some(&"f".repeat(64)),
    )
    .unwrap();
    assert_eq!(provenance.manifest_sha256, bundle.manifest_sha256);
    assert_eq!(provenance.artifact_sha256(), bundle.manifest_sha256);
    assert_eq!(provenance.bundle_sha256, "");

    // A manifest that is not the pinned one is still refused, even when the
    // artifact digest is the true one.
    let error = provenance_for_bundle(
        &paths.sources_lock_path(),
        "legacy",
        Channel::Stable,
        &"0".repeat(64),
        Some(&bundle.artifact_sha256),
    )
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("pin-mismatch:"), "{error}");
    assert!(error.contains("manifest"), "{error}");
}
