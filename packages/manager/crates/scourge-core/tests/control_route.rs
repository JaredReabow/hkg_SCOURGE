// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS1b: the manager control route and its one-shot capability.
//!
//! Registration correctness, not authorization. Every package daemon on the
//! unit is root (`car` is UID 0), so a forged request from a root package is a
//! documented non-goal (docs/26 §3) — there is deliberately no passing
//! "forged caller is refused" test here, because a token, socket mode or
//! `SO_PEERCRED` uid cannot make that claim true.
//!
//! Offline only; nothing here is car-validated.

use scourge_core::control::{self, Counters, Intent, Target};
use scourge_core::guard::MutationGuard;
use scourge_core::manifest::ContributionDescriptor;
use scourge_core::registry;
use scourge_core::state::{Installed, Paths};
use scourge_core::transaction::Engine;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn unique(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "scourge-control-{prefix}-{}-{}-{}",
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

fn install(
    paths: &Paths,
    id: &str,
    descriptors: Vec<ContributionDescriptor>,
    services: Vec<String>,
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
        files: Vec::new(),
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

fn publish_next(paths: &Paths) -> u64 {
    let revision = paths.bump_registry_rev().unwrap();
    registry::publish(paths, revision).unwrap();
    revision
}

fn install_and_publish(paths: &Paths, package: &str, id: &str) -> u64 {
    install(paths, package, vec![descriptor(package, id, 10)], Vec::new());
    publish_next(paths)
}

/// Mint with the caller's counters. The generation defaults to the committed
/// one, so a test only states the counter it is probing.
fn mint(
    paths: &Paths,
    host: &str,
    id: &str,
    intent: &Intent,
    state_revision: &str,
    core_rev: u64,
) -> anyhow::Result<control::Capability> {
    let guard = MutationGuard::acquire(paths, "control-mint")?;
    control::mint(
        paths,
        &guard,
        &Target::new(host, id),
        intent,
        &Counters::new(state_revision, core_rev),
    )
}

fn mint_at_committed(
    paths: &Paths,
    host: &str,
    id: &str,
    intent: &Intent,
    core_rev: u64,
) -> anyhow::Result<control::Capability> {
    let committed = paths.registry_rev().unwrap().to_string();
    mint(paths, host, id, intent, &committed, core_rev)
}

fn redeem(
    paths: &Paths,
    capability: &control::Capability,
    intent: &Intent,
    core_rev: u64,
) -> anyhow::Result<control::Redemption> {
    let guard = MutationGuard::acquire(paths, "control-redeem")?;
    control::redeem(paths, &guard, capability, intent, core_rev)
}

fn code(error: &anyhow::Error) -> String {
    control::denial_of(error)
        .map(|denial| denial.code.to_string())
        .unwrap_or_else(|| format!("{error:#}"))
}

fn text(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

#[test]
fn unknown_id_is_unregistered_and_removed_id_is_revoked() {
    let (_root, paths) = fixture("unknown");
    install(&paths, "a", vec![descriptor("a", "x", 10)], Vec::new());
    publish_next(&paths);

    let unknown = mint_at_committed(&paths, "tweaks", "nope", &Intent::value(json!(true)), 4)
        .unwrap_err();
    assert_eq!(code(&unknown), "unregistered", "{}", text(&unknown));

    // A withdrawn id is denied while the tombstone is retained...
    Engine::for_test(&paths).remove("a").unwrap();
    let revoked = mint_at_committed(&paths, "tweaks", "x", &Intent::value(json!(true)), 4)
        .unwrap_err();
    assert_eq!(code(&revoked), "revoked", "{}", text(&revoked));
    assert!(text(&revoked).contains("withdrawn"), "{}", text(&revoked));

    // ...and unregistered again once the ownership has expired, which is a
    // different code because the id is no longer known at all.
    for _ in 0..registry::TOMBSTONE_GENERATIONS {
        publish_next(&paths);
    }
    let expired = mint_at_committed(&paths, "tweaks", "x", &Intent::value(json!(true)), 4)
        .unwrap_err();
    assert_eq!(code(&expired), "unregistered", "{}", text(&expired));
}

#[test]
fn registry_generation_rejects_lower_and_higher_values_independently() {
    let (_root, paths) = fixture("generation");
    let revision = install_and_publish(&paths, "a", "x");
    let intent = Intent::value(json!(false));

    let stale = mint(
        &paths,
        "tweaks",
        "x",
        &intent,
        &(revision - 1).to_string(),
        5,
    )
    .unwrap_err();
    assert_eq!(code(&stale), "stale-generation", "{}", text(&stale));
    let future = mint(
        &paths,
        "tweaks",
        "x",
        &intent,
        &(revision + 1).to_string(),
        5,
    )
    .unwrap_err();
    assert_eq!(code(&future), "future-generation", "{}", text(&future));
    let missing = mint(&paths, "tweaks", "x", &intent, "", 5).unwrap_err();
    assert_eq!(code(&missing), "invalid-request", "{}", text(&missing));

    let capability = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 5).unwrap();
    assert_eq!(capability.registry_generation, revision.to_string());
    let redemption = redeem(&paths, &capability, &intent, 5).unwrap();
    assert_eq!(redemption.owner_package, "a");
    assert_eq!(redemption.registry_generation, revision.to_string());
}

#[test]
fn core_revision_is_bound_separately_and_rejects_lower_and_higher_values() {
    let (_root, paths) = fixture("core-rev");
    let revision = install_and_publish(&paths, "a", "x");
    let intent = Intent::value(json!(true));
    let capability = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 12).unwrap();
    assert_eq!(capability.core_rev, 12);

    // The two counters are never compared to each other: `core_rev` is equal
    // to the registry generation here and both still hold independently.
    let same_value = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), revision).unwrap();
    assert_eq!(same_value.registry_generation, revision.to_string());

    let stale = redeem(&paths, &capability, &intent, 11).unwrap_err();
    assert_eq!(code(&stale), "stale-generation", "{}", text(&stale));
    let future = redeem(&paths, &capability, &intent, 13).unwrap_err();
    assert_eq!(code(&future), "future-generation", "{}", text(&future));

    // A refused counter is not a redemption: the capability is still usable
    // with its own value.
    let redeemed = redeem(&paths, &capability, &intent, 12).unwrap();
    assert_eq!(redeemed.core_rev, 12);

    // A core revision of 0 is a missing counter, not a valid one.
    let zero = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 0).unwrap_err();
    assert_eq!(code(&zero), "invalid-request", "{}", text(&zero));
}

#[test]
fn a_nonce_is_consumed_once_and_a_replay_is_refused() {
    let (_root, paths) = fixture("replay");
    let revision = install_and_publish(&paths, "a", "x");
    let intent = Intent::value(json!(false));
    let capability = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 7).unwrap();

    let first = redeem(&paths, &capability, &intent, 7).unwrap();
    assert_eq!(first.id, "x");
    let replay = redeem(&paths, &capability, &intent, 7).unwrap_err();
    assert_eq!(code(&replay), "replayed-nonce", "{}", text(&replay));
    assert!(
        text(&replay).contains(&capability.nonce),
        "the refusal names the nonce: {}",
        text(&replay)
    );

    // A fresh mint gets a fresh nonce, so the route is not permanently wedged.
    let next = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 7).unwrap();
    assert_ne!(next.nonce, capability.nonce);
    redeem(&paths, &next, &intent, 7).unwrap();
}

#[test]
fn an_expired_capability_is_refused_and_its_reservation_is_dropped() {
    let (_root, paths) = fixture("expiry");
    let revision = install_and_publish(&paths, "a", "x");
    let intent = Intent::run();
    let guard = MutationGuard::acquire(&paths, "control-mint").unwrap();
    let capability = control::mint_with_ttl(
        &paths,
        &guard,
        &Target::new("tweaks", "x"),
        &intent,
        &Counters::new(revision.to_string(), 3),
        0,
    )
    .unwrap();
    drop(guard);

    let expired = redeem(&paths, &capability, &intent, 3).unwrap_err();
    assert_eq!(code(&expired), "expired-capability", "{}", text(&expired));
    // A second attempt reports expiry again, not a replay of a consumed nonce.
    let again = redeem(&paths, &capability, &intent, 3).unwrap_err();
    assert_eq!(code(&again), "expired-capability", "{}", text(&again));
}

#[test]
fn transfer_denies_the_old_issuer_and_allows_the_new_one() {
    let (_root, paths) = fixture("transfer");
    let first = install_and_publish(&paths, "a", "x");
    // The target must declare the apply service it inherits, or the transfer
    // is refused before the capability is ever minted.
    install(
        &paths,
        "b",
        Vec::new(),
        vec!["tweaks-core.service".into()],
    );
    let second = publish_next(&paths);
    assert_eq!(second, first + 1);

    let intent = Intent::value(json!(true));
    let old = mint(&paths, "tweaks", "x", &intent, &second.to_string(), 9).unwrap();
    assert_eq!(old.owner_package, "a");

    let generation = paths.registry_rev().unwrap();
    Engine::for_test(&paths)
        .transfer("tweaks", "x", "b", generation)
        .unwrap();
    let third = paths.registry_rev().unwrap();
    assert_eq!(third, generation + 1);

    // The capability minted for the old issuer is revoked: the id moved.
    let refused = redeem(&paths, &old, &intent, 9).unwrap_err();
    assert_eq!(code(&refused), "revoked", "{}", text(&refused));
    assert!(
        text(&refused).contains("issuer a") && text(&refused).contains("owned by b"),
        "{}",
        text(&refused)
    );

    // The new issuer mints and redeems under the new generation.
    let new = mint(&paths, "tweaks", "x", &intent, &third.to_string(), 9).unwrap();
    assert_eq!(new.owner_package, "b");
    assert_eq!(new.owner_manifest_sha256, "manifest-b");
    let redemption = redeem(&paths, &new, &intent, 9).unwrap();
    assert_eq!(redemption.owner_package, "b");

    // A mint for the old issuer's generation is stale, not silently accepted.
    let stale = mint(&paths, "tweaks", "x", &intent, &second.to_string(), 9).unwrap_err();
    assert_eq!(code(&stale), "stale-generation", "{}", text(&stale));
}

#[test]
fn removal_between_mint_and_redeem_revokes_the_capability() {
    let (_root, paths) = fixture("concurrent-removal");
    let revision = install_and_publish(&paths, "a", "x");
    let intent = Intent::value(json!(false));
    let capability = mint(&paths, "tweaks", "x", &intent, &revision.to_string(), 2).unwrap();

    // The removal holds the same guard and publishes a new generation.
    Engine::for_test(&paths).remove("a").unwrap();
    assert!(paths.registry_rev().unwrap() > revision);

    let refused = redeem(&paths, &capability, &intent, 2).unwrap_err();
    assert_eq!(code(&refused), "revoked", "{}", text(&refused));
}

#[test]
fn the_capability_authorizes_exactly_one_intent() {
    let (_root, paths) = fixture("intent");
    let revision = install_and_publish(&paths, "a", "x");
    let capability = mint(
        &paths,
        "tweaks",
        "x",
        &Intent::value(json!(true)),
        &revision.to_string(),
        1,
    )
    .unwrap();

    let other_value = redeem(&paths, &capability, &Intent::value(json!(false)), 1).unwrap_err();
    assert_eq!(code(&other_value), "capability-mismatch", "{}", text(&other_value));
    let as_action = redeem(&paths, &capability, &Intent::run(), 1).unwrap_err();
    assert_eq!(code(&as_action), "capability-mismatch", "{}", text(&as_action));

    // The refused attempts did not burn the capability.
    redeem(&paths, &capability, &Intent::value(json!(true)), 1).unwrap();
}

#[test]
fn the_route_is_refused_while_a_transaction_is_pending() {
    let (_root, paths) = fixture("pending");
    let revision = install_and_publish(&paths, "a", "x");
    let txn = paths.transactions().join("pending-1-1");
    fs::create_dir_all(&txn).unwrap();
    fs::write(txn.join("pending"), b"pending\n").unwrap();

    let refused = mint_at_committed(&paths, "tweaks", "x", &Intent::value(json!(true)), 1)
        .unwrap_err();
    let refusal = scourge_core::guard::refusal_of(&refused).expect("guard refusal");
    assert_eq!(refusal.code(), "transaction-pending");
    assert_eq!(revision, paths.registry_rev().unwrap());
}

#[test]
fn a_receipt_that_no_longer_declares_the_id_is_unowned() {
    let (_root, paths) = fixture("unowned");
    install_and_publish(&paths, "a", "x");
    // The published generation still names `a`, but the receipt lost the id:
    // the receipt re-read refuses rather than trusting the registry alone.
    let mut receipt = Installed::load(&paths, "a").unwrap().unwrap();
    receipt.ui_contributions = Vec::new();
    receipt.save(&paths).unwrap();

    let refused = mint_at_committed(&paths, "tweaks", "x", &Intent::value(json!(true)), 1)
        .unwrap_err();
    assert_eq!(code(&refused), "unowned", "{}", text(&refused));
}

#[test]
fn an_unknown_host_is_a_malformed_request() {
    let (_root, paths) = fixture("host");
    install_and_publish(&paths, "a", "x");
    let refused = mint_at_committed(&paths, "apps", "x", &Intent::value(json!(true)), 1)
        .unwrap_err();
    assert_eq!(code(&refused), "invalid-request", "{}", text(&refused));
}
