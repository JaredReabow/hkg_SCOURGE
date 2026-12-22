// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS1a slice 2: the upgrade fence, its journal, boot accounting and the
//! healthy record.
//!
//! These are offline acceptance tests for the restart/healthcheck lane: every
//! crash window the journal can be caught in is reproduced by writing the exact
//! on-disk state a crash leaves, then replaying it. No service is started, no
//! `systemctl` is called and no unit file is rewritten; the tests that need a
//! handoff drive `self apply`'s core path under a real [`MutationGuard`].

use scourge_core::guard::{self, MutationGuard, Refusal};
use scourge_core::manager::{self, ManagerRecord, Selection, SIGNATURE_NONE};
use scourge_core::state::{Job, Paths};
use scourge_core::upgrade::{self, Degraded, Step};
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
        "scourge-upgrade-{prefix}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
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

/// A test root with a fixture boot id, an empty state tree and a factory tree
/// holding every role, so a fallback has something to exec.
fn fixture(prefix: &str) -> Fixture {
    let root = unique(prefix);
    let bootfile = root.join("proc/sys/kernel/random/boot_id");
    fs::create_dir_all(bootfile.parent().unwrap()).unwrap();
    fs::write(&bootfile, "boot-a\n").unwrap();
    let paths = Paths::for_test(&root);
    paths.ensure_dirs().unwrap();
    let factory = manager::factory_root(&paths);
    fs::create_dir_all(factory.join("bin")).unwrap();
    for role in manager::MANAGER_ROLES {
        write_exec(&factory.join("bin").join(role), role.as_bytes());
    }
    Fixture { root, paths }
}

impl Fixture {
    /// Simulate the next boot: the boot id is the ownership token, so changing
    /// it is what makes an attempt a second attempt.
    fn next_boot(&self, boot: &str) {
        fs::write(self.root.join("proc/sys/kernel/random/boot_id"), boot).unwrap();
    }
}

/// Build a candidate generation tree the way a build ships it: pinned
/// binaries, the fixed units, and a `manager.json` that names both.
fn candidate(dir: &Path, version: &str, build: &str, salt: &str) -> ManagerRecord {
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::create_dir_all(dir.join("systemd")).unwrap();
    fs::create_dir_all(dir.join("share")).unwrap();
    let mut bins = BTreeMap::new();
    for role in manager::MANAGER_ROLES {
        let bytes = format!("{role} {version}+{build} {salt}").into_bytes();
        write_exec(&dir.join("bin").join(role), &bytes);
        bins.insert(role.to_string(), util::sha256_bytes(&bytes));
    }
    let unit_list = units();
    for unit in &unit_list {
        fs::write(
            dir.join("systemd").join(unit),
            format!("[Unit]\nDescription={unit}\n"),
        )
        .unwrap();
    }
    let record = ManagerRecord {
        schema: 1,
        version: version.to_string(),
        commit: "dd82aa5".to_string(),
        build_id: build.to_string(),
        bins,
        units: unit_list,
        signature: SIGNATURE_NONE.to_string(),
    };
    let mut bytes = serde_json::to_vec_pretty(&record).unwrap();
    bytes.push(b'\n');
    fs::write(dir.join(manager::MANAGER_JSON), bytes).unwrap();
    record
}

/// Install one generation the unfenced way, so a test starts from a selected
/// generation with a known history.
fn install(fixture: &Fixture, version: &str, build: &str, salt: &str) -> String {
    let dir = fixture.root.join(format!("cand-{build}"));
    candidate(&dir, version, build, salt);
    manager::install(&fixture.paths, &dir)
        .unwrap()
        .generation
}

/// The journal and fence a crash at `step` leaves behind, written exactly as
/// `self apply` writes them.
fn crashed_at(fixture: &Fixture, step: Step, generation: &str, previous: &str) {
    let paths = &fixture.paths;
    let journal = upgrade::Journal {
        schema: 1,
        step,
        generation: generation.to_string(),
        prev_generation: previous.to_string(),
        boot_id: paths.boot_id(),
        handoff_id: "handoff-crash-1".to_string(),
        updated_at: util::now_epoch(),
    };
    upgrade::save_journal(paths, &journal).unwrap();
    let fence = serde_json::json!({
        "schema": 1,
        "handoff_id": journal.handoff_id,
        "generation": journal.generation,
        "prev_generation": journal.prev_generation,
        "boot_id": journal.boot_id,
        "opened_at": journal.updated_at,
    });
    fs::write(paths.upgrade_fence(), serde_json::to_vec(&fence).unwrap()).unwrap();
}

fn healthy(fixture: &Fixture, generation: &str, handoff: &str) {
    let record = serde_json::json!({
        "schema": 1,
        "generation": generation,
        "handoff_id": handoff,
        "boot_id": fixture.paths.boot_id(),
        "verdict": "healthy",
        "checked_at": util::now_epoch(),
    });
    fs::write(
        fixture.paths.manager_health(),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
}

fn current(fixture: &Fixture) -> Option<String> {
    manager::read_current(&fixture.paths).unwrap()
}

fn refusal(error: &anyhow::Error) -> Option<Refusal> {
    guard::refusal_of(error)
}

#[test]
fn nothing_is_replayed_without_a_journal_or_a_fence() {
    let fixture = fixture("idle");
    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "idle", "{out:?}");
    assert!(!upgrade::fence_held(&fixture.paths));
    assert_eq!(current(&fixture), None, "a replay must not move the selector");
}

#[test]
fn a_fence_before_the_rename_keeps_the_previous_generation_and_clears_the_fence() {
    let fixture = fixture("fence-only");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let second = "0.7.0+build-b";
    crashed_at(&fixture, Step::Fence, second, &first);

    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "previous", "{out:?}");
    assert_eq!(out.generation, first);
    assert_eq!(current(&fixture).as_deref(), Some(first.as_str()));
    assert!(
        !upgrade::fence_held(&fixture.paths),
        "the fence must be cleared: nothing was switched"
    );
    let journal = upgrade::load_journal(&fixture.paths).unwrap().unwrap();
    assert_eq!(journal.step, Step::Released);
    assert!(!fixture.paths.manager_generation(second).exists());
}

#[test]
fn a_fence_at_drained_also_replays_to_the_previous_generation() {
    let fixture = fixture("drained");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    crashed_at(&fixture, Step::Drained, "0.7.0+build-b", &first);
    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "previous", "{out:?}");
    assert_eq!(out.generation, first);
    assert!(!upgrade::fence_held(&fixture.paths));
}

#[test]
fn a_rename_intent_that_never_reached_the_selector_replays_to_the_previous() {
    let fixture = fixture("intent-not-applied");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    crashed_at(&fixture, Step::RenameIntent, "0.7.0+build-b", &first);
    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "previous", "{out:?}");
    assert_eq!(out.generation, first);
    assert_eq!(current(&fixture).as_deref(), Some(first.as_str()));
    assert!(!upgrade::fence_held(&fixture.paths));
}

#[test]
fn a_rename_intent_with_the_selector_moved_is_treated_as_renamed() {
    let fixture = fixture("intent-applied");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    // The rename landed, the `renamed` fsync did not: the selector is the tie
    // breaker, and it names the candidate.
    crashed_at(&fixture, Step::RenameIntent, &second, &first);
    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "candidate", "{out:?}");
    assert_eq!(out.attempt.as_ref().unwrap().attempts, 1);
    assert_eq!(current(&fixture).as_deref(), Some(second.as_str()));
    assert!(upgrade::fence_held(&fixture.paths));
}

#[test]
fn a_renamed_handoff_counts_an_attempt_once_per_boot_id() {
    let fixture = fixture("count-once");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &second, &first);

    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "candidate", "{out:?}");
    assert_eq!(out.attempt.as_ref().unwrap().attempts, 1);
    assert!(out.attempt.as_ref().unwrap().counted);
    // The same boot again: the launcher already counted, so this must not.
    let again = upgrade::record_attempt(&fixture.paths, &second).unwrap();
    assert!(!again.counted);
    assert_eq!(again.attempts, 1, "one boot is one attempt");
    // A second boot is a second attempt.
    fixture.next_boot("boot-b");
    let second_boot = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(second_boot.state, "candidate", "{second_boot:?}");
    assert_eq!(second_boot.attempt.as_ref().unwrap().attempts, 2);
    assert!(upgrade::fence_held(&fixture.paths), "the fence stays held");
}

#[test]
fn a_matching_healthy_record_commits_the_handoff() {
    let fixture = fixture("commit");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &second, &first);
    healthy(&fixture, &second, "handoff-crash-1");

    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "committed", "{out:?}");
    assert_eq!(out.generation, second);
    assert_eq!(current(&fixture).as_deref(), Some(second.as_str()));
    assert!(!upgrade::fence_held(&fixture.paths));
    assert_eq!(
        upgrade::load_journal(&fixture.paths).unwrap().unwrap().step,
        Step::Released
    );
    assert!(upgrade::load_degraded(&fixture.paths).is_none());
}

#[test]
fn a_stale_healthy_record_from_an_earlier_apply_never_counts() {
    let fixture = fixture("stale-health");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &second, &first);
    // A success from an earlier handoff: right generation, wrong handoff id.
    healthy(&fixture, &second, "handoff-someone-else");

    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "candidate", "{out:?}");
    assert_eq!(out.attempt.as_ref().unwrap().attempts, 1);
    assert!(upgrade::fence_held(&fixture.paths));
}

#[test]
fn three_attempts_revert_to_the_factory_tree_and_keep_the_reason() {
    let fixture = fixture("three-strikes");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &second, &first);

    let one = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(one.attempt.as_ref().unwrap().attempts, 1, "{one:?}");
    fixture.next_boot("boot-b");
    let two = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(two.attempt.as_ref().unwrap().attempts, 2, "{two:?}");
    fixture.next_boot("boot-c");
    let three = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(three.state, "reverted", "{three:?}");
    assert_eq!(
        three.generation, "factory",
        "three failed boots go back to the image-baked tree"
    );
    assert_eq!(three.previous, first);
    assert_eq!(current(&fixture), None, "the selector is removed");

    let degraded: Degraded = upgrade::load_degraded(&fixture.paths).expect("a reason is recorded");
    assert_eq!(degraded.generation, second);
    assert!(
        degraded.reason.contains("never reported healthy"),
        "{}",
        degraded.reason
    );
    assert_eq!(degraded.attempts, 3);
    assert!(!upgrade::fence_held(&fixture.paths));
    assert!(
        !upgrade::probe(&fixture.paths).unwrap().ready,
        "the factory tree after a revert is the degraded state, not a clean boot"
    );
    assert_eq!(
        upgrade::attempts_for(&fixture.paths, &second),
        0,
        "reverting clears that generation's counters"
    );
    assert_eq!(
        upgrade::load_journal(&fixture.paths).unwrap().unwrap().step,
        Step::Released
    );
}

#[test]
fn a_second_generations_counters_survive_another_generations_revert() {
    let fixture = fixture("counters-isolated");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    // Both generations have spent a boot.
    upgrade::record_attempt(&fixture.paths, &first).unwrap();
    upgrade::record_attempt(&fixture.paths, &second).unwrap();
    crashed_at(&fixture, Step::Renamed, &second, &first);
    fixture.next_boot("boot-b");
    upgrade::replay(&fixture.paths).unwrap();
    fixture.next_boot("boot-c");
    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "reverted", "{out:?}");
    assert_eq!(
        upgrade::attempts_for(&fixture.paths, &first),
        1,
        "another generation's counter is never touched"
    );
    assert_eq!(upgrade::attempts_for(&fixture.paths, &second), 0);
}

#[test]
fn a_reverted_generation_does_not_block_the_next_handoff() {
    // DS1017: the degraded record describes *one* generation. A revert of B
    // must not stop a later, valid C from being applied and committed.
    let fixture = fixture("degraded-not-a-wedge");
    let a = install(&fixture, "0.7.0", "build-a", "one");
    let b = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &b, &a);
    fs::remove_dir_all(fixture.paths.manager_generation(&b)).unwrap();
    let reverted = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(reverted.state, "reverted", "{reverted:?}");
    assert_eq!(reverted.generation, a);
    let degraded = upgrade::load_degraded(&fixture.paths).expect("the reason is recorded");
    assert_eq!(degraded.generation, b);

    // The surviving generation is ready, and the record is still visible.
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert!(probe.ready, "a revert of another generation is not a block: {probe:?}");
    assert_eq!(probe.generation, a);
    assert_eq!(
        probe.degraded.as_ref().map(|record| record.generation.as_str()),
        Some(b.as_str()),
        "the reason stays visible for the owner"
    );

    // The next handoff fences, clears the old reason and commits.
    let dir = fixture.root.join("cand-build-c");
    candidate(&dir, "0.7.0", "build-c", "three");
    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let outcome = upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    assert_eq!(outcome.generation, "0.7.0+build-c");
    assert!(
        upgrade::load_degraded(&fixture.paths).is_none(),
        "a new handoff supersedes the old reason"
    );
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-healthcheck").unwrap();
    let health = upgrade::healthcheck(&guard, false).unwrap();
    drop(guard);
    assert!(health.committed, "{health:?}");
    assert_eq!(current(&fixture).as_deref(), Some("0.7.0+build-c"));
    assert!(upgrade::load_degraded(&fixture.paths).is_none());

    // Boots after the commit never revert it.
    for boot in ["boot-b", "boot-c", "boot-d"] {
        fixture.next_boot(boot);
        assert_eq!(
            upgrade::replay(&fixture.paths).unwrap().state,
            "idle",
            "a committed handoff has nothing to replay"
        );
    }
    assert_eq!(current(&fixture).as_deref(), Some("0.7.0+build-c"));
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert!(probe.ready && probe.degraded.is_none(), "{probe:?}");
}

#[test]
fn a_degraded_record_still_blocks_its_own_generation() {
    let fixture = fixture("degraded-own");
    let a = install(&fixture, "0.7.0", "build-a", "one");
    let b = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &b, &a);
    fs::remove_dir_all(fixture.paths.manager_generation(&b)).unwrap();
    upgrade::replay(&fixture.paths).unwrap();
    // An owner rolls back onto the reverted generation: the probe names it, so
    // the record applies again - the reason is not cosmetic.
    assert_eq!(upgrade::load_degraded(&fixture.paths).unwrap().generation, b);
    let dir = fixture.root.join("cand-again");
    candidate(&dir, "0.7.0", "build-b", "two");
    let outcome = manager::install(&fixture.paths, &dir).unwrap();
    assert_eq!(outcome.generation, b);
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert_eq!(probe.generation, b);
    assert!(!probe.ready, "its own reason still applies: {probe:?}");
}

#[test]
fn an_interrupted_publish_is_retryable_with_the_same_build_id() {
    let fixture = fixture("publish-retry");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    // A publish that reached the versions tree but never the rename: the tree
    // exists, unselected, and no fence or journal mentions it.
    let leftover = fixture.paths.manager_generation("0.7.0+build-b");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("junk"), b"half a tree").unwrap();
    assert_eq!(current(&fixture).as_deref(), Some(first.as_str()));

    let outcome = manager::install(&fixture.paths, &dir).unwrap();
    assert_eq!(outcome.generation, "0.7.0+build-b");
    assert_eq!(
        current(&fixture).as_deref(),
        Some("0.7.0+build-b"),
        "the retry selected the replaced tree"
    );
    manager::verify_generation(&leftover).expect("the replaced tree verifies");
    assert!(!leftover.join("junk").exists(), "the leftover was replaced");

    // The selected generation is still never replaced behind the owner's back.
    let error = manager::install(&fixture.paths, &dir).unwrap_err();
    assert_eq!(manager::refusal_of(&error).unwrap().code, "generation-exists");
}

#[test]
fn a_candidate_deleted_after_the_rename_replays_to_the_previous_generation() {
    let fixture = fixture("candidate-deleted");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let second = install(&fixture, "0.7.0", "build-b", "two");
    crashed_at(&fixture, Step::Renamed, &second, &first);
    // The owner or a cleanup deleted the candidate tree after the rename.
    fs::remove_dir_all(fixture.paths.manager_generation(&second)).unwrap();

    let out = upgrade::replay(&fixture.paths).unwrap();
    assert_eq!(out.state, "reverted", "{out:?}");
    assert_eq!(out.generation, first, "the previous generation stands");
    assert_eq!(current(&fixture).as_deref(), Some(first.as_str()));
    let degraded = upgrade::load_degraded(&fixture.paths).expect("the reason is recorded");
    assert_eq!(degraded.generation, second);
    assert!(
        degraded.reason.contains("does not verify"),
        "{}",
        degraded.reason
    );
    assert!(!upgrade::fence_held(&fixture.paths));
}

#[test]
fn an_unresolvable_rename_intent_is_refused_and_names_the_step() {
    let fixture = fixture("unresolvable");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let other = install(&fixture, "0.7.0", "build-c", "three");
    crashed_at(&fixture, Step::RenameIntent, "0.7.0+build-b", &first);
    // The selector names neither the journal's previous nor its candidate.
    assert_eq!(current(&fixture).as_deref(), Some(other.as_str()));
    let error = upgrade::replay(&fixture.paths).unwrap_err();
    let refusal = manager::refusal_of(&error).expect("a typed refusal");
    assert_eq!(refusal.code, "journal-replay");
    assert_eq!(refusal.exit, manager::EXIT_REFUSED);
    let text = format!("{error:#}");
    assert!(text.contains("rename-intent"), "{text}");
    assert!(upgrade::fence_held(&fixture.paths), "a refusal keeps the fence");
}

#[test]
fn a_queued_job_blocks_the_switch_and_leaves_no_fence() {
    let fixture = fixture("drain");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let job = Job::new(
        "job-drain-1".to_string(),
        dir.display().to_string(),
        false,
        "plan-1",
        "hash",
        "fp",
        &[],
        &[],
        false,
        "unsigned",
    );
    job.save(&fixture.paths).unwrap();

    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let error = upgrade::apply(&guard, &dir).unwrap_err();
    drop(guard);
    let refusal = manager::refusal_of(&error).expect("a typed refusal");
    assert_eq!(refusal.code, "jobs-pending");
    assert_eq!(refusal.exit, manager::EXIT_BLOCKED);
    assert!(
        !upgrade::fence_held(&fixture.paths),
        "a drained switch leaves no fence"
    );
    assert_eq!(current(&fixture).as_deref(), Some(first.as_str()));
    let journal = upgrade::load_journal(&fixture.paths).unwrap().unwrap();
    assert_eq!(journal.step, Step::Released);
}

#[test]
fn apply_journals_every_step_and_leaves_the_fence_held() {
    let fixture = fixture("apply");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");

    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let outcome = upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    assert_eq!(outcome.generation, "0.7.0+build-b");
    assert_eq!(outcome.previous, first);
    assert_eq!(outcome.fence, "held");
    assert_eq!(outcome.attempt_limit, 3);
    assert_eq!(
        current(&fixture).as_deref(),
        Some("0.7.0+build-b"),
        "the selector moved"
    );
    assert!(upgrade::fence_held(&fixture.paths), "the fence is held");
    let journal = upgrade::load_journal(&fixture.paths).unwrap().unwrap();
    assert_eq!(journal.step, Step::Renamed);
    assert_eq!(journal.generation, "0.7.0+build-b");
    assert_eq!(journal.prev_generation, first);
    assert_eq!(journal.handoff_id, outcome.handoff_id);
    assert_eq!(journal.boot_id, fixture.paths.boot_id());

    // The probe names the generation and the step, and is not ready while the
    // handoff is unverified.
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert_eq!(probe.generation, "0.7.0+build-b");
    assert_eq!(probe.step, "renamed");
    assert_eq!(probe.handoff_id, outcome.handoff_id);

    // The healthcheck is the only thing that releases it.
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-healthcheck").unwrap();
    let health = upgrade::healthcheck(&guard, false).unwrap();
    drop(guard);
    assert!(health.committed, "{health:?}");
    assert_eq!(health.exit_code(), 0);
    assert!(!upgrade::fence_held(&fixture.paths));
    let record = upgrade::load_health(&fixture.paths).expect("a healthy record");
    assert_eq!(record.generation, "0.7.0+build-b");
    assert_eq!(record.handoff_id, outcome.handoff_id);
    assert_eq!(record.verdict, upgrade::VERDICT_HEALTHY);
}

#[test]
fn a_healthcheck_that_reports_another_generation_never_commits() {
    let fixture = fixture("health-mismatch");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    // A 200 that names another generation must not count: the journal's
    // handoff is edited to name a generation the selector does not run.
    let mut journal = upgrade::load_journal(&fixture.paths).unwrap().unwrap();
    journal.generation = first.clone();
    upgrade::save_journal(&fixture.paths, &journal).unwrap();
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-healthcheck").unwrap();
    let health = upgrade::healthcheck(&guard, false).unwrap();
    drop(guard);
    assert!(!health.committed, "{health:?}");
    assert_eq!(health.exit_code(), 2);
    assert!(health.reason.contains("not ready"), "{}", health.reason);
    assert!(health.reason.contains("build-a"), "{}", health.reason);
    assert!(upgrade::fence_held(&fixture.paths));
    assert!(upgrade::load_health(&fixture.paths).is_none());
}

#[test]
fn the_fence_refuses_mutators_but_recovery_and_the_selector_still_work() {
    let fixture = fixture("fence-guard");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    crashed_at(&fixture, Step::Renamed, "0.7.0+build-b", &first);
    for operation in ["apply", "remove", "adopt", "job-accept", "layout-rebuild"] {
        let error = MutationGuard::acquire(&fixture.paths, operation).unwrap_err();
        assert_eq!(refusal(&error), Some(Refusal::UpgradeFenced), "{operation}");
        assert_eq!(guard::exit_code_of(&error), Some(18));
        let text = format!("{error:#}");
        assert!(text.contains("upgrade-fenced"), "{text}");
        assert!(text.contains("rename"), "{text}");
        assert!(text.contains(guard::REPAIR_COMMAND), "{text}");
    }
    // Degraded, but not locked out: recovery, the selector and the healthcheck
    // lane stay reachable (WS1a §7).
    drop(MutationGuard::acquire_recovery(&fixture.paths).unwrap());
    drop(MutationGuard::acquire_selector(&fixture.paths, "self-rollback").unwrap());
    drop(MutationGuard::acquire_selector(&fixture.paths, "self-healthcheck").unwrap());
    // A replay clears the fence, and the mutators come back.
    upgrade::replay(&fixture.paths).unwrap();
    assert!(!upgrade::fence_held(&fixture.paths));
    drop(MutationGuard::acquire(&fixture.paths, "apply").unwrap());
}

#[test]
fn a_recovery_marker_outranks_the_fence() {
    let fixture = fixture("marker-first");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    crashed_at(&fixture, Step::Renamed, "0.7.0+build-b", &first);
    let mut marker =
        scourge_core::guard::RecoveryMarker::begin(&fixture.paths, Some("txn-1".into())).unwrap();
    marker.fail(&fixture.paths, "backup missing").unwrap();
    let error = MutationGuard::acquire(&fixture.paths, "apply").unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::RecoveryRequired));
    scourge_core::guard::RecoveryMarker::clear(&fixture.paths).unwrap();
    let error = MutationGuard::acquire(&fixture.paths, "apply").unwrap_err();
    assert_eq!(refusal(&error), Some(Refusal::UpgradeFenced));
}

#[test]
fn the_boot_attempt_token_is_one_safe_filename() {
    assert_eq!(upgrade::boot_token("08f4-11ee"), "08f4-11ee");
    assert_eq!(upgrade::boot_token("../etc/passwd"), ".._etc_passwd");
    assert_eq!(upgrade::boot_token("  "), "unknown-boot");
    assert_eq!(upgrade::boot_token("a\nb").len(), 3);
}

#[test]
fn the_selector_is_what_the_probe_reports() {
    let fixture = fixture("probe-factory");
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert!(probe.ready, "{probe:?}");
    assert_eq!(probe.generation, upgrade::FACTORY);
    assert_eq!(probe.step, "none");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let probe = upgrade::probe(&fixture.paths).unwrap();
    assert!(probe.ready, "{probe:?}");
    assert_eq!(probe.generation, first);
}

#[test]
fn the_selection_a_handoff_reports_matches_the_selector() {
    // A generation is selected only by the one symlink; the journal never
    // disagrees with it after a commit.
    let fixture = fixture("selection");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let resolution = manager::resolve(&fixture.paths).unwrap();
    assert!(matches!(resolution.selection, Selection::Generation { .. }));
    assert_eq!(resolution.selection.generation_id(), Some(first.as_str()));
}

/// Rewrite one pinned binary of a published generation, so the readiness probe
/// stops verifying it. The bytes are restored by the caller.
fn tamper(fixture: &Fixture, generation: &str, role: &str) -> Vec<u8> {
    let path = fixture
        .paths
        .manager_generation(generation)
        .join("bin")
        .join(role);
    let original = fs::read(&path).unwrap();
    write_exec(&path, b"not the pinned bytes");
    original
}

#[test]
fn a_readiness_clock_waits_for_a_candidate_that_is_not_up_yet() {
    let fixture = fixture("budget-slow");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let applied = upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    let second = applied.generation;
    assert_ne!(second, first);

    // A restart that takes a while: the tree is not ready when the probe
    // starts, and becomes ready inside the budget.
    let original = tamper(&fixture, &second, "scourged");
    let repair = fixture.paths.manager_generation(&second).join("bin/scourged");
    let helper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        write_exec(&repair, &original);
    });
    let health = upgrade::healthcheck_wait(
        &fixture.paths,
        std::time::Duration::from_secs(5),
        std::time::Duration::from_millis(50),
        false,
    )
    .unwrap();
    helper.join().unwrap();
    assert!(health.committed, "the clock expired before the tree came up: {health:?}");
    assert_eq!(health.generation, second);
    assert!(!upgrade::fence_held(&fixture.paths));
    assert_eq!(current(&fixture).as_deref(), Some(second.as_str()));
}

#[test]
fn a_readiness_clock_that_expires_reports_waiting_and_counts_one_boot() {
    let fixture = fixture("budget-expired");
    install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let applied = upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    let second = applied.generation;
    let _original = tamper(&fixture, &second, "scourged");

    let health = upgrade::healthcheck_wait(
        &fixture.paths,
        std::time::Duration::from_millis(300),
        std::time::Duration::from_millis(25),
        false,
    )
    .unwrap();
    assert!(!health.committed && !health.reverted, "{health:?}");
    // However many polls ran, the boot spent exactly one attempt: the counter
    // is per boot id, so a waiting probe cannot spend the three strikes itself.
    assert_eq!(health.attempt.as_ref().unwrap().attempts, 1, "{health:?}");
    assert_eq!(upgrade::attempts_for(&fixture.paths, &second), 1);
    assert!(upgrade::fence_held(&fixture.paths), "a waiting probe keeps the fence");
    assert!(!health.is_idle(), "a waiting handoff is not an idle boot");
    assert!(
        upgrade::load_health(&fixture.paths).is_none(),
        "a waiting probe never writes a healthy record"
    );
}

#[test]
fn an_idle_boot_is_green_for_the_unit() {
    let fixture = fixture("idle-green");
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-healthcheck").unwrap();
    let health = upgrade::healthcheck(&guard, false).unwrap();
    drop(guard);
    assert!(health.is_idle(), "{health:?}");
    assert_eq!(health.exit_code(), 2, "the plain exit code still says degraded");
}

#[test]
fn a_revert_drops_the_selector_and_keeps_the_reason() {
    let fixture = fixture("revert");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    let dir = fixture.root.join("cand-build-b");
    candidate(&dir, "0.7.0", "build-b", "two");
    let guard = MutationGuard::acquire(&fixture.paths, "self-apply").unwrap();
    let applied = upgrade::apply(&guard, &dir).unwrap();
    drop(guard);
    let second = applied.generation;
    assert!(upgrade::fence_held(&fixture.paths));
    assert!(upgrade::attempts_for(&fixture.paths, &second) == 0);

    // Reachable while the fence is held: the rollback unit is exactly the
    // caller that must still work when the handoff is not healthy.
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-revert").unwrap();
    let outcome = upgrade::revert_to_factory(&guard, "the probe never came up").unwrap();
    drop(guard);

    assert_eq!(outcome.state, "reverted", "{outcome:?}");
    assert_eq!(outcome.generation, second);
    assert_eq!(outcome.step, Step::Renamed.name());
    assert_eq!(current(&fixture), None, "the selector is gone, so the factory runs");
    assert!(!upgrade::fence_held(&fixture.paths), "a revert releases the fence");
    let degraded = upgrade::load_degraded(&fixture.paths).expect("a reason is recorded");
    assert_eq!(degraded.generation, second);
    assert_eq!(degraded.reason, "the probe never came up");
    assert!(upgrade::load_health(&fixture.paths).is_none());
    let journal = upgrade::load_journal(&fixture.paths).unwrap().unwrap();
    assert_eq!(journal.step, Step::Released);
    assert_eq!(
        upgrade::probe(&fixture.paths).unwrap().generation,
        upgrade::FACTORY
    );
    // Another generation's history is untouched.
    assert_eq!(upgrade::attempts_for(&fixture.paths, &first), 0);
}

#[test]
fn a_revert_on_the_factory_tree_changes_nothing() {
    let fixture = fixture("revert-idle");
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-revert").unwrap();
    let outcome = upgrade::revert_to_factory(&guard, upgrade::REVERT_REASON).unwrap();
    drop(guard);
    assert_eq!(outcome.state, "already-factory", "{outcome:?}");
    assert!(
        upgrade::load_degraded(&fixture.paths).is_none(),
        "an idle boot has nothing to record"
    );
    assert_eq!(current(&fixture), None);
}

#[test]
fn a_revert_before_the_rename_names_the_candidate_that_never_ran() {
    let fixture = fixture("revert-fence-only");
    let first = install(&fixture, "0.7.0", "build-a", "one");
    crashed_at(&fixture, Step::Fence, "0.7.0+build-b", &first);
    let guard = MutationGuard::acquire_selector(&fixture.paths, "self-revert").unwrap();
    let outcome = upgrade::revert_to_factory(&guard, upgrade::REVERT_REASON).unwrap();
    drop(guard);
    // The handoff in flight is what the probe gave up on, so the record names
    // the candidate, not the healthy generation the selector still pointed at.
    assert_eq!(outcome.state, "reverted", "{outcome:?}");
    assert_eq!(outcome.generation, "0.7.0+build-b");
    assert_eq!(outcome.step, Step::Fence.name());
    assert_eq!(current(&fixture), None, "an explicit revert puts the factory tree back");
    assert!(!upgrade::fence_held(&fixture.paths));
    let degraded = upgrade::load_degraded(&fixture.paths).expect("a reason is recorded");
    assert_eq!(degraded.generation, "0.7.0+build-b");
    // The generation that never ran has no counters, and the previous
    // generation's history is untouched.
    assert_eq!(upgrade::attempts_for(&fixture.paths, "0.7.0+build-b"), 0);
    assert_eq!(upgrade::attempts_for(&fixture.paths, &first), 0);
}

#[test]
fn an_idle_root_never_waits_out_the_budget() {
    // The unit's normal boot: no handoff in flight, so the probe must answer
    // immediately instead of holding the boot for the 120 s clock.
    let fixture = fixture("budget-idle");
    let started = std::time::Instant::now();
    let health = upgrade::healthcheck_wait(
        &fixture.paths,
        std::time::Duration::from_secs(30),
        std::time::Duration::from_millis(200),
        false,
    )
    .unwrap();
    assert!(health.is_idle(), "{health:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "an idle probe waited {:?}",
        started.elapsed()
    );
}
