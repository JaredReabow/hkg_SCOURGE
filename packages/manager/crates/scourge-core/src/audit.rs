// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The operation audit trail (`state/audit/events.jsonl`).
//!
//! One JSON object per line, written twice per transaction: an `intent` before
//! the first effect on the target tree and an `outcome` after the commit
//! record. The intent is inside the mutation's failure semantics — if it
//! cannot be written and fsynced, the mutation does not run. The outcome is
//! not: a commit that already landed is never undone by a logging failure, so
//! the failure sets `state/audit.status=degraded` and the receipt carries
//! `audit: degraded`.
//!
//! An `intent` with no matching `outcome` means the process died between the
//! two; the reader reports that transaction as `interrupted` instead of
//! guessing a result.
//!
//! The trail is a storage guardrail, not tamper-proof evidence: it is bounded
//! (one rotation at [`EVENTS_MAX_BYTES`]) and every reader skips a malformed
//! line with a count rather than failing the command.

use crate::state::Paths;
use crate::util::{atomic_write, fsync_dir, now_epoch};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The trail file, relative to [`Paths::audit`].
pub const EVENTS: &str = "events.jsonl";
/// Trail health, relative to [`Paths::state`]. Absent means healthy.
pub const STATUS: &str = "audit.status";
/// `status` value written when a post-commit append failed.
pub const DEGRADED: &str = "degraded";
/// Healthy `status` value, also written into every receipt.
pub const OK: &str = "ok";
/// Boundary for the trail before one rotation.
pub const EVENTS_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// How many events `audit` returns when the caller names no limit.
pub const DEFAULT_LIMIT: usize = 200;
/// Upper bound a `--limit` is clamped to, so one command cannot page the whole
/// rotated trail into a terminal.
pub const MAX_LIMIT: usize = 5000;
/// The actor recorded for every package-manager mutation.
pub const ACTOR: &str = "scourge-pkg";

/// Phase of an event: the effect is about to happen.
pub const INTENT: &str = "intent";
/// Phase of an event: the transaction reached its commit record.
pub const OUTCOME: &str = "outcome";
/// `result` of an intent: the write has not been committed yet.
pub const PENDING: &str = "pending";
/// `result` of an outcome that committed an install or upgrade.
pub const APPLIED: &str = "applied";
/// `result` of an outcome that committed a removal.
pub const REMOVED: &str = "removed";
/// `result` of an outcome whose transaction rolled back.
pub const ROLLED_BACK: &str = "rolled-back";
/// `result` of an outcome whose transaction failed without a clean rollback.
pub const FAILED: &str = "failed";
/// `result` the reader reports for an intent that never got an outcome.
pub const INTERRUPTED: &str = "interrupted";

/// The five fields every line must carry. A line missing one is malformed and
/// counted, never interpreted.
pub const REQUIRED_FIELDS: &[&str] = &["time", "actor", "operation", "package", "result"];

fn schema_one() -> u32 {
    1
}

/// One audit line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    #[serde(default = "schema_one")]
    pub schema: u32,
    /// Unix epoch seconds.
    pub time: u64,
    pub actor: String,
    pub operation: String,
    pub package: String,
    pub result: String,
    /// [`INTENT`] or [`OUTCOME`]; empty on a line a future writer adds.
    #[serde(default)]
    pub phase: String,
    /// Transaction id, shared by the intent and its outcome. This is the join
    /// key, never the line number.
    #[serde(default)]
    pub transaction: String,
    #[serde(default)]
    pub detail: String,
}

impl Event {
    pub fn new(
        transaction: &str,
        operation: &str,
        package: &str,
        result: &str,
        phase: &str,
        detail: &str,
    ) -> Event {
        Event {
            schema: schema_one(),
            time: now_epoch(),
            actor: ACTOR.to_string(),
            operation: operation.to_string(),
            package: package.to_string(),
            result: result.to_string(),
            phase: phase.to_string(),
            transaction: transaction.to_string(),
            detail: detail.to_string(),
        }
    }
}

/// Trail health as recorded by the last failing append.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailStatus {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub transaction: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub at: u64,
}

impl TrailStatus {
    pub fn degraded(&self) -> bool {
        self.status == DEGRADED
    }
}

/// What `scourge-pkg audit` found.
#[derive(Debug, Clone, Default)]
pub struct AuditLog {
    /// The events returned, oldest first, capped at the requested limit.
    pub events: Vec<Event>,
    /// Valid lines in the file, before the limit.
    pub valid: usize,
    /// Lines that were not a well-formed event.
    pub skipped: usize,
    /// Transactions with an intent and no outcome.
    pub interrupted: Vec<String>,
}

/// Append one event. The caller decides whether a failure blocks the effect:
/// [`record_intent`] does, [`record_outcome`] degrades instead.
pub fn append(paths: &Paths, event: &Event) -> Result<()> {
    let path = paths.audit_events();
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    append_durable(&path, line.as_bytes(), EVENTS_MAX_BYTES)
}

/// Rotate one generation when the cap would be exceeded, then append and sync
/// both the file and its directory. A new dirent that is not fsynced can
/// vanish in a power cut, which would silently lose the intent.
fn append_durable(path: &Path, line: &[u8], max_bytes: u64) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("audit path has no parent: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("cannot create {}", parent.display()))?;
    let current = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if current + line.len() as u64 > max_bytes {
        let rotated = std::path::PathBuf::from(format!("{}.1", path.display()));
        let _ = fs::remove_file(&rotated);
        if path.exists() {
            fs::rename(path, &rotated)
                .with_context(|| format!("cannot rotate {}", path.display()))?;
        }
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o640)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.write_all(line)
        .with_context(|| format!("cannot append to {}", path.display()))?;
    file.sync_data()
        .with_context(|| format!("cannot fsync {}", path.display()))?;
    drop(file);
    fsync_dir(parent)
}

/// Record the intent for a mutation. **Blocking**: the caller must not take
/// the effect when this fails, because an unrecorded mutation is exactly what
/// the trail exists to prevent.
pub fn record_intent(
    paths: &Paths,
    transaction: &str,
    operation: &str,
    package: &str,
    detail: &str,
) -> Result<()> {
    if crate::failpoint::fail_at("audit-intent") {
        return Err(anyhow::anyhow!("injected audit failure at audit-intent")).with_context(|| {
            format!("cannot record the audit intent for transaction {transaction}")
        });
    }
    let event = Event::new(transaction, operation, package, PENDING, INTENT, detail);
    append(paths, &event).with_context(|| {
        format!("cannot record the audit intent for transaction {transaction}")
    })
}

/// Record the outcome for a mutation. **Best effort**: returns `true` when the
/// trail took it, `false` when it did not — and then leaves
/// `state/audit.status=degraded` naming the transaction and the error, so the
/// missing outcome is visible instead of silent. A commit that already landed
/// is never undone here.
pub fn record_outcome(
    paths: &Paths,
    transaction: &str,
    operation: &str,
    package: &str,
    result: &str,
    detail: &str,
) -> bool {
    if crate::failpoint::fail_at("audit-outcome") {
        degrade(paths, transaction, "injected audit failure at audit-outcome");
        return false;
    }
    let event = Event::new(transaction, operation, package, result, OUTCOME, detail);
    match append(paths, &event) {
        Ok(()) => {
            // A later append proves the trail is writable again; a stale
            // degraded flag would misreport the current state.
            if status(paths).degraded() {
                clear_status(paths);
            }
            true
        }
        Err(error) => {
            degrade(paths, transaction, &format!("{error:#}"));
            false
        }
    }
}

/// Persist the degraded flag. Never fails a caller: it is already reporting a
/// failure, and a second one must not replace the first.
pub fn degrade(paths: &Paths, transaction: &str, reason: &str) -> TrailStatus {
    let record = TrailStatus {
        status: DEGRADED.to_string(),
        transaction: transaction.to_string(),
        reason: reason.to_string(),
        at: now_epoch(),
    };
    let bytes = serde_json::to_vec_pretty(&record).unwrap_or_default();
    let _ = atomic_write(&paths.audit_status(), &bytes, 0o640, 0, 0, None);
    record
}

/// Remove the degraded flag; only a successful append or an owner repair
/// clears it.
pub fn clear_status(paths: &Paths) {
    let path = paths.audit_status();
    if path.exists() {
        let _ = fs::remove_file(&path);
        if let Some(parent) = path.parent() {
            let _ = fsync_dir(parent);
        }
    }
}

/// Read the recorded trail health. An unreadable record is reported as
/// degraded, never as healthy.
pub fn status(paths: &Paths) -> TrailStatus {
    let path = paths.audit_status();
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(TrailStatus {
            status: DEGRADED.to_string(),
            transaction: String::new(),
            reason: format!("unreadable audit status {}", path.display()),
            at: 0,
        }),
        Err(_) => TrailStatus::default(),
    }
}

/// True when `value` has every field [`REQUIRED_FIELDS`] names, with `time`
/// numeric and the rest non-empty strings.
fn is_event(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if object.get("time").and_then(Value::as_u64).is_none() {
        return false;
    }
    for field in ["actor", "operation", "package", "result"] {
        match object.get(field).and_then(Value::as_str) {
            Some(text) if !text.is_empty() => {}
            _ => return false,
        }
    }
    true
}

/// Read the trail. Read-only: a missing file is an empty trail, and neither a
/// malformed line nor a missing file ever creates or rewrites anything.
pub fn read(paths: &Paths, limit: usize) -> AuditLog {
    let mut log = AuditLog::default();
    let Ok(text) = fs::read_to_string(paths.audit_events()) else {
        return log;
    };
    let limit = limit.min(MAX_LIMIT);
    let mut intents: Vec<String> = Vec::new();
    let mut outcomes: Vec<String> = Vec::new();
    let mut parsed: Vec<Event> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            // A trailing newline is normal; a blank line is not an event.
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            log.skipped += 1;
            continue;
        };
        if !is_event(&value) {
            log.skipped += 1;
            continue;
        }
        let Ok(event) = serde_json::from_value::<Event>(value) else {
            log.skipped += 1;
            continue;
        };
        if !event.transaction.is_empty() {
            match event.phase.as_str() {
                INTENT => intents.push(event.transaction.clone()),
                OUTCOME => outcomes.push(event.transaction.clone()),
                _ => {}
            }
        }
        parsed.push(event);
    }
    log.valid = parsed.len();
    for transaction in intents {
        if !outcomes.contains(&transaction) && !log.interrupted.contains(&transaction) {
            log.interrupted.push(transaction);
        }
    }
    // `--limit` keeps the newest tail: the last N lines in file order.
    let start = parsed.len().saturating_sub(limit);
    log.events = parsed.split_off(start);
    log
}

/// The document `audit --json` prints and the support bundle carries, plus the
/// log it was built from so a text caller does not read the trail twice.
pub fn summary(paths: &Paths, limit: usize) -> (AuditLog, Value) {
    let log = read(paths, limit);
    let status = status(paths);
    let document = json!({
        "schema": 1,
        "status": if status.degraded() { DEGRADED } else { OK },
        "degraded": if status.degraded() { json!(status) } else { Value::Null },
        "count": log.events.len(),
        "valid": log.valid,
        "skipped": log.skipped,
        "interrupted": log.interrupted,
        "events": log.events.clone(),
    });
    (log, document)
}

/// The document alone.
pub fn report(paths: &Paths, limit: usize) -> Value {
    summary(paths, limit).1
}

/// One text line per event, in file order.
pub fn render(log: &AuditLog) -> Vec<String> {
    log.events
        .iter()
        .map(|event| {
            let mut line = format!(
                "{} {} {} {} {}{}",
                event.time,
                event.phase,
                event.actor,
                event.operation,
                event.package,
                if event.transaction.is_empty() {
                    String::new()
                } else {
                    format!(" txn={}", event.transaction)
                }
            );
            line.push_str(&format!(" result={}", event.result));
            if !event.detail.is_empty() {
                line.push_str(&format!(" detail={}", event.detail));
            }
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    fn root(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "scourge-audit-{name}-{}-{}",
            std::process::id(),
            now_epoch()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let paths = Paths::for_test(&dir);
        paths.ensure_dirs().unwrap();
        paths
    }

    #[test]
    fn intent_then_outcome_share_one_transaction_id() {
        let paths = root("order");
        record_intent(&paths, "demo-1", "apply", "demo", "plan abc").unwrap();
        assert!(record_outcome(&paths, "demo-1", "apply", "demo", APPLIED, ""));
        let lines: Vec<String> = std::io::BufReader::new(
            fs::File::open(paths.audit_events()).unwrap(),
        )
        .lines()
        .map(|line| line.unwrap())
        .collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        let intent: Event = serde_json::from_str(&lines[0]).unwrap();
        let outcome: Event = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!(intent.phase, INTENT);
        assert_eq!(intent.result, PENDING);
        assert_eq!(outcome.phase, OUTCOME);
        assert_eq!(outcome.result, APPLIED);
        assert_eq!(intent.transaction, outcome.transaction);
        assert!(!status(&paths).degraded());
    }

    #[test]
    fn a_missing_outcome_reads_as_interrupted() {
        let paths = root("interrupted");
        record_intent(&paths, "demo-2", "apply", "demo", "").unwrap();
        let log = read(&paths, DEFAULT_LIMIT);
        assert_eq!(log.interrupted, vec!["demo-2".to_string()]);
        assert_eq!(log.valid, 1);
    }

    #[test]
    fn malformed_lines_are_counted_not_fatal() {
        let paths = root("malformed");
        fs::write(
            paths.audit_events(),
            concat!(
                "{\"time\":1,\"actor\":\"scourge-pkg\",\"operation\":\"apply\",\"package\":\"a\",\"result\":\"applied\"}\n",
                "{not json\n",
                "{\"time\":2,\"actor\":\"scourge-pkg\",\"operation\":\"apply\",\"package\":\"b\"}\n",
                "[]\n",
                "{\"time\":3,\"actor\":\"scourge-pkg\",\"operation\":\"apply\",\"package\":\"c\",\"result\":\"applied\"}\n",
            ),
        )
        .unwrap();
        let before = fs::read(paths.audit_events()).unwrap();
        let log = read(&paths, DEFAULT_LIMIT);
        assert_eq!(log.skipped, 3, "missing result, bad JSON and a bare array");
        assert_eq!(log.valid, 2);
        assert_eq!(fs::read(paths.audit_events()).unwrap(), before, "the reader never writes");
    }

    #[test]
    fn the_limit_returns_the_newest_tail() {
        let paths = root("limit");
        for index in 0..5 {
            record_intent(&paths, &format!("txn-{index}"), "apply", "demo", "").unwrap();
        }
        let log = read(&paths, 2);
        assert_eq!(log.valid, 5);
        assert_eq!(log.events.len(), 2);
        assert_eq!(log.events[1].transaction, "txn-4");
    }

    #[test]
    fn a_failed_outcome_degrades_the_trail_and_a_later_append_clears_it() {
        let paths = root("degraded");
        // A directory where the trail file belongs: every append fails, with
        // no permission bit the test has to depend on.
        fs::create_dir_all(paths.audit_events()).unwrap();
        assert!(!record_outcome(&paths, "demo-3", "apply", "demo", APPLIED, ""));
        let degraded = status(&paths);
        assert!(degraded.degraded());
        assert_eq!(degraded.transaction, "demo-3");
        assert!(degraded.reason.contains("events.jsonl"), "{}", degraded.reason);
        // A receipt written under the degraded flag is what reports it.
        let report = report(&paths, DEFAULT_LIMIT);
        assert_eq!(report["status"], DEGRADED);
        assert_eq!(report["degraded"]["transaction"], "demo-3");
        fs::remove_dir(paths.audit_events()).unwrap();
        assert!(record_outcome(&paths, "demo-4", "apply", "demo", APPLIED, ""));
        assert!(!status(&paths).degraded());
    }

    #[test]
    fn an_unreadable_status_record_is_degraded_not_healthy() {
        let paths = root("status-unreadable");
        fs::write(paths.audit_status(), b"not json").unwrap();
        assert!(status(&paths).degraded());
    }
}
