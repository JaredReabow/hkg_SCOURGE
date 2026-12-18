// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! One mutation guard at the core boundary.
//!
//! Every mutating surface — apply, remove, adoption, config, layout rebuild,
//! service control, job accept/execute, and the package-source/transfer lanes
//! when they land — takes this guard exactly once and passes it down. The
//! guard owns `state/install.lock`; no inner caller may take it again, because
//! `flock` on a second descriptor in the same process fails rather than
//! nesting. That failure is what the no-double-lock test watches for.
//!
//! Refusals are stable, machine-readable conditions:
//!
//! - `transaction-pending` (exit 17, HTTP 409): a transaction started and never
//!   finished; recovery must complete first.
//! - `recovery-required` (exit 18, HTTP 409): a recovery attempt ran and did
//!   not verify; the `recovery.marker` records why.
//! - `upgrade-fenced` (exit 18, HTTP 409): a manager handoff is not healthy
//!   yet, so `state/upgrade.fence` is held; only a healthy generation or
//!   `recover` releases it.
//!
//! There is no override. `recovery.marker` is written when recovery starts and
//! is removed only after recovery verifies success — never at startup, never
//! by a mutator, and never by a `--force` flag (there is none).

use crate::state::Paths;
use crate::util::{append_bounded, atomic_write, exclusive_lock, now_epoch};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

/// The repair command named by every refusal and by the CLI.
pub const REPAIR_COMMAND: &str = "scourge-pkg recover";
/// Stable `scourge-pkg` exit code for `transaction-pending`.
pub const EXIT_TRANSACTION_PENDING: i32 = 17;
/// Stable `scourge-pkg` exit code for `recovery-required`.
pub const EXIT_RECOVERY_REQUIRED: i32 = 18;
/// Stable `scourge-pkg` exit code for `upgrade-fenced`.
pub const EXIT_UPGRADE_FENCED: i32 = 18;

/// Durable in-flight marker inside a transaction directory.
pub const PENDING_MARKER: &str = "pending";
/// Ownership record written next to [`PENDING_MARKER`].
pub const PENDING_RECORD: &str = "pending.lock";
/// Durable recovery marker under `state/`.
pub const RECOVERY_MARKER: &str = "recovery.marker";

/// Why a mutation was refused. `code` is the stable wire/CLI spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TransactionPending,
    RecoveryRequired,
    /// A manager handoff is not healthy yet: `state/upgrade.fence` is held, so
    /// the manager itself is mid-switch (WS1a §5/§7).
    UpgradeFenced,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Refusal::TransactionPending => "transaction-pending",
            Refusal::RecoveryRequired => "recovery-required",
            Refusal::UpgradeFenced => "upgrade-fenced",
        }
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Refusal::TransactionPending => EXIT_TRANSACTION_PENDING,
            Refusal::RecoveryRequired => EXIT_RECOVERY_REQUIRED,
            Refusal::UpgradeFenced => EXIT_UPGRADE_FENCED,
        }
    }

    pub fn http_status(self) -> u16 {
        409
    }
}

/// The guard's typed refusal, carried through `anyhow` so every surface maps
/// it to the same code without string matching.
#[derive(Debug)]
pub struct GuardError {
    pub refusal: Refusal,
    pub detail: String,
}

impl GuardError {
    pub fn new(refusal: Refusal, detail: impl Into<String>) -> GuardError {
        GuardError {
            refusal,
            detail: detail.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        self.refusal.code()
    }

    pub fn exit_code(&self) -> i32 {
        self.refusal.exit_code()
    }
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}; repair with `{}`",
            self.refusal.code(),
            self.detail,
            REPAIR_COMMAND
        )
    }
}

impl std::error::Error for GuardError {}

/// The refusal a failed call carries, if it was the guard that refused.
pub fn refusal_of(error: &anyhow::Error) -> Option<Refusal> {
    error.downcast_ref::<GuardError>().map(|e| e.refusal)
}

/// The stable exit code for a failed `scourge-pkg` call.
pub fn exit_code_of(error: &anyhow::Error) -> Option<i32> {
    refusal_of(error).map(Refusal::exit_code)
}

/// The stable HTTP error body for a refused request.
pub fn http_body(error: &anyhow::Error) -> Option<serde_json::Value> {
    let guard = error.downcast_ref::<GuardError>()?;
    Some(serde_json::json!({
        "ok": false,
        "error": guard.code(),
        "message": guard.detail.clone(),
        "repair": REPAIR_COMMAND,
        "exit_code": guard.exit_code(),
    }))
}

/// Who holds (or last held) `install.lock`. A PID alone is not ownership:
/// after a reboot the same PID belongs to an unrelated process, so the boot id
/// is the ownership token.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LockOwner {
    pub pid: u32,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub operation: String,
}

impl LockOwner {
    pub fn current(operation: &str, boot_id: &str) -> LockOwner {
        LockOwner {
            pid: std::process::id(),
            boot_id: boot_id.to_string(),
            started_at: now_epoch(),
            operation: operation.to_string(),
        }
    }

    /// PID liveness only. Whether the PID *owns* the lock is decided by the
    /// boot id and by `flock`, never by this alone.
    pub fn pid_is_live(&self) -> bool {
        Path::new(&format!("/proc/{}", self.pid)).exists()
    }

    fn describe(&self) -> String {
        format!(
            "holder pid={} boot={} operation={} started={} (pid {})",
            self.pid,
            if self.boot_id.is_empty() {
                "unknown"
            } else {
                &self.boot_id
            },
            if self.operation.is_empty() {
                "unknown"
            } else {
                &self.operation
            },
            self.started_at,
            if self.pid_is_live() { "live" } else { "dead" }
        )
    }
}

pub fn owner_path(paths: &Paths) -> PathBuf {
    paths.state().join("install.lock.owner")
}

/// Read the durable lock owner record. A record can outlive its holder (the
/// process died with the lock, or the unit rebooted); it is evidence, not
/// authority.
pub fn lock_owner(paths: &Paths) -> Option<LockOwner> {
    let bytes = fs::read(owner_path(paths)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Ownership record for a pending transaction. Written before the pending
/// marker, so a cross-boot leftover names the boot that started it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingRecord {
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub txn_id: String,
    #[serde(default)]
    pub plan_hash: String,
    #[serde(default)]
    pub started_at: u64,
}

/// Record the transaction's ownership. Written *before* [`PENDING_MARKER`], so
/// a crash between the two writes leaves a harmless orphan record rather than
/// a marker with no owner. Callers use [`mark_pending`], not this directly.
pub fn begin_pending(paths: &Paths, txn_dir: &Path, txn: &str, plan_hash: &str) -> Result<()> {
    let record = PendingRecord {
        boot_id: paths.boot_id(),
        txn_id: txn.to_string(),
        plan_hash: plan_hash.to_string(),
        started_at: now_epoch(),
    };
    atomic_write(
        &txn_dir.join(PENDING_RECORD),
        &serde_json::to_vec_pretty(&record)?,
        0o600,
        0,
        0,
        None,
    )
}

/// Make a transaction in-flight: fsynced ownership record first, then the
/// pending marker. This is the only writer of the marker, so the ordering
/// cannot drift between call sites: a crash window can leave `pending.lock`
/// without `pending`, never `pending` without its ownership record.
pub fn mark_pending(
    paths: &Paths,
    txn_dir: &Path,
    txn: &str,
    plan_hash: &str,
) -> Result<()> {
    begin_pending(paths, txn_dir, txn, plan_hash)?;
    atomic_write(
        &txn_dir.join(PENDING_MARKER),
        b"pending\n",
        0o644,
        0,
        0,
        None,
    )
}

/// Clear the pending marker and its ownership record. Callers do this only
/// after the completion marker (or the rollback marker) is fsynced.
pub fn clear_pending(txn_dir: &Path) {
    let _ = fs::remove_file(txn_dir.join(PENDING_RECORD));
    let _ = fs::remove_file(txn_dir.join(PENDING_MARKER));
}

pub fn pending_record(txn_dir: &Path) -> Option<PendingRecord> {
    let bytes = fs::read(txn_dir.join(PENDING_RECORD)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// A recovery attempt that has not verified. Present means every mutation is
/// refused with `recovery-required`; only a verified recovery removes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryMarker {
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub txn_id: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub boot_id: String,
}

impl RecoveryMarker {
    pub fn load(paths: &Paths) -> Option<RecoveryMarker> {
        let bytes = fs::read(paths.recovery_marker()).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        atomic_write(
            &paths.recovery_marker(),
            &serde_json::to_vec_pretty(self)?,
            0o600,
            0,
            0,
            None,
        )
    }

    /// Write the marker before recovery touches anything. Attempts accumulate
    /// across restarts so a repeatedly failing repair is visible.
    pub fn begin(paths: &Paths, txn_id: Option<String>) -> Result<RecoveryMarker> {
        let attempts = Self::load(paths).map(|m| m.attempts).unwrap_or(0) + 1;
        let marker = RecoveryMarker {
            reason: "recovery in progress".to_string(),
            txn_id: txn_id.unwrap_or_default(),
            attempts,
            started_at: now_epoch(),
            boot_id: paths.boot_id(),
        };
        marker.save(paths)?;
        Ok(marker)
    }

    /// A failed attempt leaves the marker behind with the reason it failed.
    pub fn fail(&mut self, paths: &Paths, reason: impl Into<String>) -> Result<()> {
        self.reason = reason.into();
        self.save(paths)
    }

    /// Remove the marker. Only a verified recovery calls this.
    pub fn clear(paths: &Paths) -> Result<()> {
        let path = paths.recovery_marker();
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| anyhow::anyhow!("cannot clear {}: {e}", path.display()))?;
            crate::util::fsync_dir(path.parent().unwrap_or(paths.state().as_path()))?;
        }
        Ok(())
    }
}

/// The one mutation guard. Hold it for the whole mutating operation and pass
/// it down; a second acquisition in the same process is refused by `flock`.
pub struct MutationGuard<'a> {
    paths: &'a Paths,
    _lock: File,
    owner: LockOwner,
    stale: Option<LockOwner>,
}

impl std::fmt::Debug for MutationGuard<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MutationGuard")
            .field("operation", &self.owner.operation)
            .field("stale", &self.stale)
            .finish()
    }
}

impl<'a> MutationGuard<'a> {
    /// Acquire for a mutating operation. A pending transaction or an uncleared
    /// recovery marker refuses the operation before it touches anything.
    pub fn acquire(paths: &'a Paths, operation: &str) -> Result<MutationGuard<'a>> {
        let guard = Self::take(paths, operation)?;
        guard.check_mutatable(operation)?;
        Ok(guard)
    }

    /// Acquire for recovery itself: the repair path must still be reachable
    /// while the marker or a pending transaction exists.
    pub fn acquire_recovery(paths: &'a Paths) -> Result<MutationGuard<'a>> {
        Self::take(paths, "recover")
    }

    /// Acquire for the manager selector itself. `self rollback` must stay
    /// reachable while a fence or a recovery marker exists (WS1a §6): the
    /// manager cannot be repaired through a package transaction, so the
    /// selector is serialised against every other mutator but skips the
    /// mutatability check — exactly like `acquire_recovery`.
    pub fn acquire_selector(paths: &'a Paths, operation: &str) -> Result<MutationGuard<'a>> {
        Self::take(paths, operation)
    }

    fn take(paths: &'a Paths, operation: &str) -> Result<MutationGuard<'a>> {
        paths.ensure_dirs()?;
        let path = paths.lock();
        let lock = match exclusive_lock(&path) {
            Ok(lock) => lock,
            Err(error) => return Err(busy(paths, &path, &error)),
        };
        let boot_id = paths.boot_id();
        let owner = LockOwner::current(operation, &boot_id);
        // We hold the lock, so any record still on disk belongs to a process
        // that no longer holds it: a crash in this boot (PID may even have been
        // reused) or a previous boot. Report it; never treat PID liveness as
        // ownership and never delete another holder's file.
        let stale = lock_owner(paths).filter(|previous| *previous != owner);
        if let Some(previous) = &stale {
            let same_boot = previous.boot_id == boot_id;
            let line = format!(
                "{} lock-owner-override {} same_boot={} current_boot={} operation={}",
                now_epoch(),
                previous.describe(),
                same_boot,
                boot_id,
                operation
            );
            let _ = append_bounded(&paths.audit().join("lock.log"), &line, 256 * 1024);
        }
        atomic_write(
            &owner_path(paths),
            &serde_json::to_vec_pretty(&owner)?,
            0o600,
            0,
            0,
            None,
        )?;
        Ok(MutationGuard {
            paths,
            _lock: lock,
            owner,
            stale,
        })
    }

    fn check_mutatable(&self, operation: &str) -> Result<()> {
        // Failed recovery outranks a pending transaction: the pending one may
        // be exactly what recovery could not finish.
        if let Some(marker) = RecoveryMarker::load(self.paths) {
            return Err(GuardError::new(
                Refusal::RecoveryRequired,
                format!(
                    "recovery attempt {} did not complete ({}{}): {}",
                    marker.attempts,
                    if marker.boot_id.is_empty() {
                        "unknown boot".to_string()
                    } else {
                        format!("boot {}", marker.boot_id)
                    },
                    if marker.txn_id.is_empty() {
                        String::new()
                    } else {
                        format!(", transaction {}", marker.txn_id)
                    },
                    if marker.reason.is_empty() {
                        "no reason recorded".to_string()
                    } else {
                        marker.reason.clone()
                    }
                ),
            )
            .into());
        }
        // A held upgrade fence outranks a pending transaction: the manager is
        // mid-handoff, so the packages a transaction would touch are not the
        // problem the owner has to clear first.
        if crate::upgrade::fence_held(self.paths) {
            let journal = crate::upgrade::load_journal(self.paths)?;
            let detail = match &journal {
                Some(journal) => format!(
                    "an upgrade to generation {} is fenced at step {} (handoff {}, boot {}); only \
                     a healthy generation releases it",
                    journal.generation,
                    journal.step.name(),
                    if journal.handoff_id.is_empty() {
                        "unknown"
                    } else {
                        &journal.handoff_id
                    },
                    if journal.boot_id.is_empty() {
                        "unknown"
                    } else {
                        &journal.boot_id
                    }
                ),
                None => "an upgrade fence is held with no journal; only a healthy generation \
                         releases it"
                    .to_string(),
            };
            return Err(GuardError::new(Refusal::UpgradeFenced, detail).into());
        }
        if let Some(txn) = crate::transaction::pending_transaction(self.paths)? {
            let detail = match pending_record(Path::new(&txn)) {
                Some(record) => format!(
                    "a pending transaction {txn} must be recovered before {operation} (boot {}, txn {}, started {})",
                    if record.boot_id.is_empty() {
                        "unknown"
                    } else {
                        &record.boot_id
                    },
                    if record.txn_id.is_empty() {
                        "unknown"
                    } else {
                        &record.txn_id
                    },
                    record.started_at
                ),
                None => format!(
                    "a pending transaction {txn} must be recovered before {operation}"
                ),
            };
            return Err(GuardError::new(Refusal::TransactionPending, detail).into());
        }
        Ok(())
    }

    /// The owner record this guard replaced, if any. Reporting it is how a
    /// stale record owned by a live PID is surfaced instead of being stolen.
    pub fn stale_owner(&self) -> Option<&LockOwner> {
        self.stale.as_ref()
    }

    pub fn paths(&self) -> &'a Paths {
        self.paths
    }

    pub fn operation(&self) -> &str {
        &self.owner.operation
    }
}

impl Drop for MutationGuard<'_> {
    fn drop(&mut self) {
        // Only remove the record we wrote; a record that is not ours is
        // evidence, and deleting it would hide an interrupted holder.
        if lock_owner(self.paths).as_ref() == Some(&self.owner) {
            let _ = fs::remove_file(owner_path(self.paths));
        }
        // `_lock` closes after this, releasing the flock.
    }
}

/// A live holder is reported with its ownership record; it is never stolen,
/// and its file is never removed by the caller that lost the race.
fn busy(paths: &Paths, path: &Path, error: &anyhow::Error) -> anyhow::Error {
    let holder = match lock_owner(paths) {
        Some(owner) => format!("{}; not stolen", owner.describe()),
        None => format!("holder unknown ({error}); not stolen"),
    };
    anyhow::anyhow!(
        "another SCOURGE transaction is already running ({}: would block); {holder}",
        path.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::sha256_bytes;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique(prefix: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "scourge-guard-{prefix}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proc/sys/kernel/random")).unwrap();
        root
    }

    fn test_paths(root: &Path, boot: &str) -> Paths {
        fs::write(root.join("proc/sys/kernel/random/boot_id"), boot).unwrap();
        let paths = Paths::for_test(root);
        paths.ensure_dirs().unwrap();
        paths
    }

    fn set_boot(root: &Path, boot: &str) {
        fs::write(root.join("proc/sys/kernel/random/boot_id"), boot).unwrap();
    }

    fn pending(paths: &Paths, txn: &str) {
        let dir = paths.transactions().join(txn);
        fs::create_dir_all(&dir).unwrap();
        begin_pending(paths, &dir, txn, &sha256_bytes(b"plan")).unwrap();
        fs::write(dir.join(PENDING_MARKER), b"pending\n").unwrap();
    }

    #[test]
    fn pending_transaction_refuses_every_operation() {
        let root = unique("pending");
        let paths = test_paths(&root, "boot-a");
        pending(&paths, "demo-1");
        for operation in [
            "apply",
            "remove",
            "adopt",
            "config",
            "layout-rebuild",
            "service-control",
            "job-accept",
            "job-execute",
            "source-switch",
            "transfer",
        ] {
            let error = MutationGuard::acquire(&paths, operation).unwrap_err();
            assert_eq!(refusal_of(&error), Some(Refusal::TransactionPending), "{operation}");
            assert_eq!(exit_code_of(&error), Some(EXIT_TRANSACTION_PENDING));
            let text = format!("{error:#}");
            assert!(text.contains("transaction-pending"), "{text}");
            assert!(text.contains("must be recovered before"), "{text}");
            assert!(text.contains(REPAIR_COMMAND), "{text}");
        }
        // Recovery stays reachable while the transaction is pending.
        let guard = MutationGuard::acquire_recovery(&paths).unwrap();
        assert_eq!(guard.operation(), "recover");
    }

    #[test]
    fn recovery_marker_refuses_every_operation_until_verified() {
        let root = unique("marker");
        let paths = test_paths(&root, "boot-a");
        let mut marker = RecoveryMarker::begin(&paths, Some("demo-1".into())).unwrap();
        marker.fail(&paths, "backup missing").unwrap();
        for operation in ["apply", "remove", "job-accept", "layout-rebuild"] {
            let error = MutationGuard::acquire(&paths, operation).unwrap_err();
            assert_eq!(refusal_of(&error), Some(Refusal::RecoveryRequired));
            assert_eq!(exit_code_of(&error), Some(EXIT_RECOVERY_REQUIRED));
            let text = format!("{error:#}");
            assert!(text.contains("recovery-required"), "{text}");
            assert!(text.contains("backup missing"), "{text}");
            assert!(text.contains(REPAIR_COMMAND), "{text}");
        }
        // Attempts accumulate, and nothing removes the marker except success.
        let second = RecoveryMarker::begin(&paths, None).unwrap();
        assert_eq!(second.attempts, 2);
        assert_eq!(
            RecoveryMarker::load(&paths).unwrap().reason,
            "recovery in progress"
        );
        RecoveryMarker::clear(&paths).unwrap();
        assert!(RecoveryMarker::load(&paths).is_none());
        let guard = MutationGuard::acquire(&paths, "apply").unwrap();
        assert_eq!(guard.operation(), "apply");
    }

    #[test]
    fn a_live_second_acquisition_is_refused_not_nested() {
        let root = unique("nested");
        let paths = test_paths(&root, "boot-a");
        let held = MutationGuard::acquire(&paths, "apply").unwrap();
        let error = MutationGuard::acquire(&paths, "remove").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("another SCOURGE transaction is already running"), "{text}");
        assert!(text.contains("not stolen"), "{text}");
        drop(held);
        MutationGuard::acquire(&paths, "remove").unwrap();
    }

    #[test]
    fn a_stale_owner_record_with_a_live_pid_is_reported_not_trusted() {
        let root = unique("stale-live-pid");
        let paths = test_paths(&root, "boot-a");
        // A record left by a crashed holder in *another* boot, whose PID is
        // live again now (PID reuse). The flock is free, so the guard proceeds
        // - but it reports the record instead of silently inheriting it.
        let previous = LockOwner {
            pid: std::process::id(),
            boot_id: "boot-previous".into(),
            started_at: 1234,
            operation: "apply".into(),
        };
        atomic_write(
            &owner_path(&paths),
            &serde_json::to_vec_pretty(&previous).unwrap(),
            0o600,
            0,
            0,
            None,
        )
        .unwrap();
        set_boot(&root, "boot-b");
        let guard = MutationGuard::acquire(&paths, "remove").unwrap();
        let stale = guard.stale_owner().expect("a stale owner must be reported");
        assert_eq!(stale.pid, std::process::id());
        assert!(stale.pid_is_live());
        assert_eq!(stale.boot_id, "boot-previous");
        assert_eq!(
            lock_owner(&paths).unwrap().boot_id,
            "boot-b",
            "the owner record must name the boot that actually holds the lock"
        );
        let audit = fs::read_to_string(paths.audit().join("lock.log")).unwrap();
        assert!(audit.contains("lock-owner-override"), "{audit}");
        assert!(audit.contains("boot-previous"), "{audit}");
        assert!(audit.contains("same_boot=false"), "{audit}");
        drop(guard);
        assert!(
            lock_owner(&paths).is_none(),
            "releasing the guard removes its own record"
        );
    }

    #[test]
    fn a_busy_lock_reports_the_live_holder() {
        let root = unique("busy");
        let paths = test_paths(&root, "boot-a");
        let _held = exclusive_lock(&paths.lock()).unwrap();
        let owner = LockOwner::current("apply", &paths.boot_id());
        atomic_write(
            &owner_path(&paths),
            &serde_json::to_vec_pretty(&owner).unwrap(),
            0o600,
            0,
            0,
            None,
        )
        .unwrap();
        let error = MutationGuard::acquire(&paths, "remove").unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("another SCOURGE transaction is already running"), "{text}");
        assert!(text.contains(&format!("pid={}", std::process::id())), "{text}");
        assert!(text.contains("(pid live)"), "{text}");
        assert!(text.contains("not stolen"), "{text}");
    }

    #[test]
    fn the_pending_record_is_written_before_the_marker() {
        let root = unique("pending-order");
        let paths = test_paths(&root, "boot-a");
        let dir = paths.transactions().join("demo-order-1");
        fs::create_dir_all(&dir).unwrap();
        // The crash window between the two writes: the ownership record is
        // there, the marker is not. That is safe - no transaction is in flight
        // yet - and the record names the boot that would have started it.
        begin_pending(&paths, &dir, "demo-order-1", "hash").unwrap();
        assert!(dir.join(PENDING_RECORD).exists());
        assert!(!dir.join(PENDING_MARKER).exists());
        assert!(crate::transaction::pending_transaction(&paths).unwrap().is_none());
        let record = pending_record(&dir).expect("the orphan record is still readable");
        assert_eq!(record.boot_id, "boot-a");
        assert_eq!(record.txn_id, "demo-order-1");
        MutationGuard::acquire(&paths, "apply").unwrap();

        // Completing the pair makes the transaction in flight, and the marker
        // is never written without its record.
        mark_pending(&paths, &dir, "demo-order-1", "hash").unwrap();
        assert!(dir.join(PENDING_RECORD).exists());
        assert!(dir.join(PENDING_MARKER).exists());
        assert!(crate::transaction::pending_transaction(&paths).unwrap().is_some());
        clear_pending(&dir);
        assert!(!dir.join(PENDING_RECORD).exists());
        assert!(!dir.join(PENDING_MARKER).exists());
    }

    #[test]
    fn the_marker_is_only_written_through_the_guard() {
        // Structural check for the ordering above: transaction and adoption
        // call `mark_pending`, and neither writes the marker itself.
        for source in [include_str!("transaction.rs"), include_str!("adopt.rs")] {
            assert!(source.contains("crate::guard::mark_pending"));
            assert!(!source.contains("atomic_write(&txn_dir.join(\"pending\")"));
            assert!(!source.contains("atomic_write(&dir.join(\"pending\")"));
        }
    }

    #[test]
    fn every_install_lock_holder_goes_through_the_guard() {
        // One guard instance: no other module may take `install.lock` itself.
        // A direct acquisition would deadlock or fail as a second `flock`, so
        // this is a structural check, not a style preference.
        let sources = [
            include_str!("state.rs"),
            include_str!("transaction.rs"),
            include_str!("adopt.rs"),
            include_str!("layout.rs"),
            include_str!("registry.rs"),
            include_str!("builtin.rs"),
            include_str!("upgrade.rs"),
            include_str!("service.rs"),
            include_str!("../../scourged/src/lib.rs"),
        ];
        for (index, source) in sources.iter().enumerate() {
            assert!(
                !source.contains("paths.lock()"),
                "source #{index} takes install.lock directly; use guard::MutationGuard"
            );
        }
        assert!(include_str!("guard.rs").contains("paths.lock()"));
    }
}
