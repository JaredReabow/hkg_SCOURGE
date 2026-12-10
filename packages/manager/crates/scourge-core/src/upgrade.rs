// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The upgrade fence, its journal, boot accounting and the healthy record
//! (Phase 2 WS1a, second slice).
//!
//! A manager handoff is one `rename(2)` of the selector, but the state around
//! it is what makes a crash survivable:
//!
//! ```text
//! state/upgrade.fence                 present while a handoff is unverified
//! state/manager/journal.json          {step,generation,prev_generation,boot_id,...}
//! state/manager/health.json           {generation,handoff_id,boot_id,verdict}
//! state/manager/degraded.json         why a handoff fell back
//! state/manager/boot-attempts/<gen>/<boot_id>
//! ```
//!
//! The journal is rewritten and fsynced at every step (`fence`, `drained`,
//! `rename-intent`, `renamed`, `released`), with `rename-intent` written
//! **before** the rename and `renamed` after it. That is the whole crash
//! window: on the next boot [`replay`] reads the journal, then the selector,
//! and decides. The fence is the gate — without it nothing is replayed, and
//! while it is present every normal mutator refuses with exit 18 while
//! `recover`, `self status`, `self rollback` and `self healthcheck` stay
//! reachable.
//!
//! Retries are boot-only (WS1a §2): [`record_attempt`] creates one marker per
//! (generation, boot id), so a unit that restarts inside one boot cannot spend
//! a second attempt, and a fork that dies before `exec` still counts because
//! `scourge-launch` records the attempt before it execs. Three attempts on one
//! generation revert to the factory tree and leave [`Degraded`] naming the
//! reason; no other generation's counter is touched.
//!
//! Nothing in this module starts a service except [`restart`], which the caller
//! runs only after releasing the mutation lock.

use crate::guard::{MutationGuard, REPAIR_COMMAND};
use crate::manager::{self, blocked, refused};
use crate::state::{Job, Paths};
use crate::util::{atomic_write, ensure_parent, fsync_dir, now_epoch};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Name of the durable fence inside `state/`.
pub const FENCE: &str = "upgrade.fence";
/// The journal inside `state/manager/`.
pub const JOURNAL: &str = "journal.json";
/// The healthy record inside `state/manager/`.
pub const HEALTH: &str = "health.json";
/// The degraded record inside `state/manager/`.
pub const DEGRADED: &str = "degraded.json";
/// Boot attempt counters inside `state/manager/`.
pub const ATTEMPTS: &str = "boot-attempts";
/// How many boots one generation may spend before it is reverted (WS1a §2).
pub const ATTEMPT_LIMIT: u32 = 3;
/// The generation id reported when the factory tree is what runs.
pub const FACTORY: &str = "factory";
/// Verdict a healthy record carries. Anything else never counts.
pub const VERDICT_HEALTHY: &str = "healthy";
/// Units a switch restarts, in order. The healthcheck unit is deliberately
/// absent: it observes the handoff, so the switch only ever *starts* it (once,
/// after the restart), never restarts it. A restart would re-probe inside the
/// same boot and buy the candidate nothing: [`record_attempt`] counts once per
/// boot, so a retry loop could spend no second attempt and would only spin.
pub const RESTART_UNITS: &[&str] = &[
    "scourged.service",
    "scourge-logd.service",
    "scourge-micomd.service",
    "scourge-term.service",
];
/// The boot probe. It runs the factory binary, so it cannot be a generation's.
pub const HEALTHCHECK_UNIT: &str = "scourge-manager-healthcheck.service";
/// The explicit repair. The healthcheck unit starts it after a failed probe;
/// it is never enabled, because a boot with no handoff in flight has nothing
/// to roll back.
pub const ROLLBACK_UNIT: &str = "scourge-manager-rollback.service";
/// The readiness clock the healthcheck unit passes in (seconds). The unit's
/// `TimeoutStartSec` is larger, so the probe reports its own failure and can
/// still hand off to the rollback unit instead of being killed mid-write.
pub const HEALTH_BUDGET_SECS: u64 = 120;
/// Default gap between readiness polls. The unit leaves it at the default; the
/// offline tests shorten it so a simulated slow restart stays cheap.
pub const HEALTH_INTERVAL_MS: u64 = 2000;
/// Why a rollback fell back to the factory tree. Kept in `degraded.json`, and
/// stable enough that `self status` can be grepped for it.
pub const REVERT_REASON: &str =
    "the manager healthcheck reported an unhealthy handoff; the factory tree runs until the next \
     verified handoff";

/// One journal step. Serialized kebab-case: the spellings are part of the
/// contract (`recover --json` and the boot log quote them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// The fence is written and the lock is still held.
    Fence,
    /// The job queue is empty; the switch may proceed.
    Drained,
    /// Written and fsynced **before** the selector rename.
    RenameIntent,
    /// Written and fsynced after the rename; the fence is still held.
    Renamed,
    /// The handoff is finished: healthy, or reverted to the factory tree.
    Released,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::Fence => "fence",
            Step::Drained => "drained",
            Step::RenameIntent => "rename-intent",
            Step::Renamed => "renamed",
            Step::Released => "released",
        }
    }
}

/// The one journal record. It is replaced wholesale at every step, so a torn
/// write is impossible: `atomic_write` renames a fully fsynced file into place.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Journal {
    #[serde(default)]
    pub schema: u32,
    pub step: Step,
    pub generation: String,
    /// Empty when the previous selection was the factory tree.
    #[serde(default)]
    pub prev_generation: String,
    #[serde(default)]
    pub boot_id: String,
    /// Minted by `self apply`; the healthy record only counts when it matches.
    #[serde(default)]
    pub handoff_id: String,
    #[serde(default)]
    pub updated_at: u64,
}

/// The fence file. Its presence is the truth; the body is what a refusal and
/// `recover` quote, so a fence written without a journal still blocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fence {
    #[serde(default)]
    pub schema: u32,
    pub handoff_id: String,
    pub generation: String,
    #[serde(default)]
    pub prev_generation: String,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub opened_at: u64,
}

/// The healthy record (WS1a §6). A stale success from an earlier apply never
/// counts: both the generation and the handoff id must match the journal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthRecord {
    #[serde(default)]
    pub schema: u32,
    pub generation: String,
    #[serde(default)]
    pub handoff_id: String,
    #[serde(default)]
    pub boot_id: String,
    pub verdict: String,
    #[serde(default)]
    pub checked_at: u64,
}

/// What an explicit rollback did: `reverted` means the selector was dropped and
/// the reason recorded, `already-factory` means the factory tree already ran.
#[derive(Debug, Clone, Serialize)]
pub struct RevertOutcome {
    pub state: &'static str,
    /// The generation the revert gave up on. Empty when the factory tree ran
    /// and no record named a failed generation.
    pub generation: String,
    pub reason: String,
    pub step: String,
    pub attempts: u32,
}

impl RevertOutcome {
    pub fn line(&self) -> String {
        let mut out = format!("revert={} generation={}", self.state, self.generation);
        if !self.reason.is_empty() {
            out.push_str(&format!(" reason={}", self.reason));
        }
        out.push_str(&format!(" step={} attempts={}", self.step, self.attempts));
        out
    }
}

/// Why a handoff fell back. Kept after the counters are cleared, so the owner
/// can see why the manager is on the factory tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Degraded {
    #[serde(default)]
    pub schema: u32,
    pub generation: String,
    pub reason: String,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub at: u64,
}

/// One generation's attempt line after [`record_attempt`].
#[derive(Debug, Clone, Serialize)]
pub struct Attempt {
    pub generation: String,
    pub boot_id: String,
    pub attempts: u32,
    /// False when this boot already counted: the marker is created once.
    pub counted: bool,
    pub limit: u32,
}

/// What the readiness probe reports. `--ready` is this, as JSON.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub ready: bool,
    pub generation: String,
    pub step: String,
    pub handoff_id: String,
    /// The last revert, as history. It makes this probe not-ready only when it
    /// names the generation this probe resolved, or when the factory tree is
    /// running because of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded: Option<Degraded>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// What a replay decided. `state` is the stable spelling scripts act on.
#[derive(Debug, Clone, Serialize)]
pub struct ReplayOutcome {
    pub state: &'static str,
    pub generation: String,
    pub previous: String,
    pub step: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Attempt>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub detail: String,
}

impl ReplayOutcome {
    /// One line, in the shape the rest of the CLI prints.
    pub fn line(&self) -> String {
        let mut out = format!(
            "replay={} generation={} step={}",
            self.state, self.generation, self.step
        );
        if !self.reason.is_empty() {
            out.push_str(&format!(" reason={}", self.reason));
        }
        if let Some(attempt) = &self.attempt {
            out.push_str(&format!(
                " attempts={}/{}",
                attempt.attempts, attempt.limit
            ));
        }
        out
    }
}

/// What `self apply` did.
#[derive(Debug, Clone, Serialize)]
pub struct ApplyOutcome {
    pub generation: String,
    pub previous: String,
    pub dir: String,
    pub bins: usize,
    pub units: Vec<String>,
    pub handoff_id: String,
    pub fence: &'static str,
    pub restart: String,
    pub attempt_limit: u32,
}

/// What a healthcheck decided.
#[derive(Debug, Clone, Serialize)]
pub struct HealthOutcome {
    pub committed: bool,
    pub reverted: bool,
    pub generation: String,
    pub step: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Attempt>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl HealthOutcome {
    pub fn exit_code(&self) -> i32 {
        if self.committed {
            0
        } else {
            // 2 = degraded: the handoff is not healthy (spec, WS0 §4).
            2
        }
    }

    /// True when nothing was awaiting health: no `renamed` handoff and no
    /// attempt spent. `--if-pending` maps only this to exit 0, so the boot
    /// probe is green on a boot with no handoff in flight, while a handoff
    /// that is merely *waiting* for its next attempt still fails the unit.
    pub fn is_idle(&self) -> bool {
        !self.committed && !self.reverted && self.attempt.is_none()
    }

    pub fn line(&self) -> String {
        let mut out = format!(
            "health={} generation={} step={}",
            if self.committed {
                "committed"
            } else if self.reverted {
                "reverted"
            } else {
                "waiting"
            },
            self.generation,
            self.step
        );
        if let Some(attempt) = &self.attempt {
            out.push_str(&format!(
                " attempts={}/{}",
                attempt.attempts, attempt.limit
            ));
        }
        if !self.reason.is_empty() {
            out.push_str(&format!(" reason={}", self.reason));
        }
        out
    }
}

/// A boot id is a UUID in practice, but it can come from `SCOURGE_BOOT_ID` in a
/// test, so it is reduced to one safe filename token. Empty is named, never
/// silently collapsed into another boot.
pub fn boot_token(boot_id: &str) -> String {
    let trimmed = boot_id.trim();
    let token: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if token.is_empty() {
        "unknown-boot".to_string()
    } else {
        token
    }
}

pub fn load_journal(paths: &Paths) -> Result<Option<Journal>> {
    let path = paths.manager_journal();
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(refused(
                "journal-unreadable",
                format!("cannot read {}: {error}", path.display()),
            ))
        }
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| refused("journal-invalid", format!("{}: {error}", path.display())))
}

/// Write the journal and fsync it. `atomic_write` fsyncs the file *and* its
/// directory, so every step is durable before the next one can observe it.
pub fn save_journal(paths: &Paths, journal: &Journal) -> Result<()> {
    atomic_write(
        &paths.manager_journal(),
        &serde_json::to_vec_pretty(journal)?,
        0o644,
        0,
        0,
        None,
    )
}

fn advance(paths: &Paths, journal: &mut Journal, step: Step) -> Result<()> {
    journal.step = step;
    journal.updated_at = now_epoch();
    save_journal(paths, journal)
}

pub fn fence_path(paths: &Paths) -> std::path::PathBuf {
    paths.upgrade_fence()
}

/// True when the fence file exists, whether or not its body parses: the file's
/// presence is the gate, so a corrupt fence still blocks a mutation.
pub fn fence_held(paths: &Paths) -> bool {
    fs::symlink_metadata(paths.upgrade_fence()).is_ok()
}

pub fn load_fence(paths: &Paths) -> Option<Fence> {
    let bytes = fs::read(paths.upgrade_fence()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn open_fence(paths: &Paths, journal: &Journal) -> Result<()> {
    let fence = Fence {
        schema: 1,
        handoff_id: journal.handoff_id.clone(),
        generation: journal.generation.clone(),
        prev_generation: journal.prev_generation.clone(),
        boot_id: journal.boot_id.clone(),
        opened_at: now_epoch(),
    };
    atomic_write(
        &paths.upgrade_fence(),
        &serde_json::to_vec_pretty(&fence)?,
        0o600,
        0,
        0,
        None,
    )
}

fn close_fence(paths: &Paths) -> Result<()> {
    let path = paths.upgrade_fence();
    if fs::symlink_metadata(&path).is_ok() {
        fs::remove_file(&path)
            .with_context(|| format!("cannot clear {}", path.display()))?;
        fsync_dir(paths.state().as_path())?;
    }
    Ok(())
}

pub fn load_health(paths: &Paths) -> Option<HealthRecord> {
    let bytes = fs::read(paths.manager_health()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_health(paths: &Paths, record: &HealthRecord) -> Result<()> {
    atomic_write(
        &paths.manager_health(),
        &serde_json::to_vec_pretty(record)?,
        0o644,
        0,
        0,
        None,
    )
}

fn clear_health(paths: &Paths) {
    let _ = fs::remove_file(paths.manager_health());
}

pub fn load_degraded(paths: &Paths) -> Option<Degraded> {
    let bytes = fs::read(paths.manager_degraded()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_degraded(paths: &Paths, record: &Degraded) -> Result<()> {
    atomic_write(
        &paths.manager_degraded(),
        &serde_json::to_vec_pretty(record)?,
        0o644,
        0,
        0,
        None,
    )
}

/// Drop the degraded record when it no longer describes the selection, so a
/// fresh generation is not shadowed by an older revert. A record that names the
/// selected generation is kept: it is why that tree is on probation.
pub fn clear_degraded_if_other(paths: &Paths, selected: Option<&str>) -> Result<()> {
    match load_degraded(paths) {
        Some(record) if Some(record.generation.as_str()) == selected => Ok(()),
        Some(_) => clear_degraded(paths),
        None => Ok(()),
    }
}

pub fn clear_degraded(paths: &Paths) -> Result<()> {
    let path = paths.manager_degraded();
    if fs::symlink_metadata(&path).is_ok() {
        fs::remove_file(&path)
            .with_context(|| format!("cannot clear {}", path.display()))?;
        fsync_dir(paths.manager_dir().as_path())?;
    }
    Ok(())
}

/// How many boots one generation has already spent.
pub fn attempts_for(paths: &Paths, generation: &str) -> u32 {
    let dir = paths.manager_boot_attempts().join(generation);
    match fs::read_dir(&dir) {
        Ok(entries) => entries.flatten().count() as u32,
        Err(_) => 0,
    }
}

/// Count one boot of `generation`, at most once per boot id. The marker is
/// created with `create_new`, so two launchers racing for the same boot cannot
/// both count.
pub fn record_attempt(paths: &Paths, generation: &str) -> Result<Attempt> {
    manager::validate_generation_id(generation)?;
    let boot_id = paths.boot_id();
    let path = paths.manager_attempt(generation, &boot_id);
    ensure_parent(&path)?;
    let counted = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            use std::io::Write;
            file.write_all(format!("{boot_id}\n").as_bytes())
                .with_context(|| format!("cannot write {}", path.display()))?;
            file.sync_all()
                .with_context(|| format!("cannot fsync {}", path.display()))?;
            drop(file);
            fsync_dir(
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("{} has no parent", path.display()))?,
            )?;
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            return Err(anyhow::anyhow!(
                "cannot record a boot attempt at {}: {error}",
                path.display()
            ))
        }
    };
    Ok(Attempt {
        generation: generation.to_string(),
        boot_id,
        attempts: attempts_for(paths, generation),
        counted,
        limit: ATTEMPT_LIMIT,
    })
}

/// Drop one generation's counters. Reverting to the factory tree clears them
/// and keeps the reason; no other generation's counters are touched.
pub fn clear_attempts(paths: &Paths, generation: &str) -> Result<()> {
    manager::validate_generation_id(generation)?;
    let dir = paths.manager_boot_attempts().join(generation);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("cannot clear {}", dir.display()))?;
        fsync_dir(paths.manager_boot_attempts().as_path())?;
    }
    Ok(())
}

/// Mint a handoff id. It only has to differ from every earlier apply on this
/// unit, so the clock, the pid and a counter are enough.
fn mint_handoff_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "handoff-{}-{}-{}",
        now_epoch(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

fn selector(names: &str) -> Option<String> {
    if names.is_empty() {
        None
    } else {
        Some(names.to_string())
    }
}

/// The readiness probe: what this boot's selector names, whether it verifies,
/// and which journal step the handoff is at. `SCOURGE_GENERATION` wins when it
/// is set, because a role is pinned to the generation the launcher read once
/// (WS1a §3).
pub fn probe(paths: &Paths) -> Result<Probe> {
    let journal = load_journal(paths)?;
    let step = journal
        .as_ref()
        .map(|j| j.step.name().to_string())
        .unwrap_or_else(|| "none".to_string());
    let handoff_id = journal
        .as_ref()
        .map(|j| j.handoff_id.clone())
        .unwrap_or_default();
    let pinned = std::env::var_os("SCOURGE_GENERATION")
        .map(|value| value.to_string_lossy().trim().to_string())
        .filter(|value| !value.is_empty());

    let mut reason = String::new();
    let generation = match pinned {
        Some(id) => id,
        None => match manager::read_current(paths) {
            Ok(Some(id)) => id,
            Ok(None) => FACTORY.to_string(),
            Err(error) => {
                reason = format!("{error:#}");
                FACTORY.to_string()
            }
        },
    };
    let verified = if generation == FACTORY {
        match manager::verify_factory(&manager::factory_root(paths)) {
            Ok(_) => true,
            Err(error) => {
                reason = format!("{error:#}");
                false
            }
        }
    } else {
        match manager::validate_generation_id(&generation) {
            Ok(()) => match manager::verify_generation(&paths.manager_generation(&generation)) {
                Ok(_) => true,
                Err(error) => {
                    reason = format!("{error:#}");
                    false
                }
            },
            Err(error) => {
                reason = format!("{error:#}");
                false
            }
        }
    };
    // A fence held at `renamed` means the selected tree must be the candidate
    // the journal names. Anything else (a fallback to the factory tree, a
    // half-removed generation) is not ready.
    if let Some(journal) = &journal {
        if journal.step == Step::Renamed && generation != journal.generation {
            reason = format!(
                "the selector names {generation} but the handoff is {}",
                journal.generation
            );
        }
    }
    // A degraded record is history about *one* generation. It makes this probe
    // not-ready only when it names the tree being probed, or when the factory
    // tree is running because of it. A revert of B must never stop a later,
    // valid C from committing - that is the DS1017 wedge.
    let degraded = load_degraded(paths);
    if let Some(record) = &degraded {
        if record.generation == generation {
            reason = format!(
                "generation {} was reverted: {}",
                record.generation, record.reason
            );
        } else if generation == FACTORY {
            reason = format!(
                "the factory tree runs after generation {} was reverted: {}",
                record.generation, record.reason
            );
        }
    }
    Ok(Probe {
        ready: verified && reason.is_empty(),
        generation,
        step,
        handoff_id,
        degraded,
        reason,
    })
}

/// Give up on the candidate. `restore_previous` distinguishes the two reverts:
/// a candidate that no longer verifies is a bad copy, so the previous
/// generation stands; three failed boots are the update itself failing, so the
/// image-baked factory tree runs (WS1a §2).
fn fall_back(
    paths: &Paths,
    journal: &Journal,
    reason: String,
    attempts: u32,
    restore_previous: bool,
) -> Result<String> {
    let restore = selector(&journal.prev_generation)
        .filter(|_| restore_previous)
        .filter(|id| {
            manager::validate_generation_id(id).is_ok()
                && manager::verify_generation(&paths.manager_generation(id)).is_ok()
        });
    match &restore {
        Some(id) => manager::switch_current(paths, id)?,
        None => manager::drop_current(paths)?,
    }
    let target = restore.clone().unwrap_or_else(|| FACTORY.to_string());
    save_degraded(
        paths,
        &Degraded {
            schema: 1,
            generation: journal.generation.clone(),
            reason: reason.clone(),
            boot_id: paths.boot_id(),
            attempts,
            at: now_epoch(),
        },
    )?;
    clear_attempts(paths, &journal.generation)?;
    clear_health(paths);
    close_fence(paths)?;
    let mut done = journal.clone();
    advance(paths, &mut done, Step::Released)?;
    Ok(target)
}

fn commit(paths: &Paths, journal: &Journal) -> Result<()> {
    clear_attempts(paths, &journal.generation)?;
    clear_degraded(paths)?;
    // The healthy record stays: it is the evidence the handoff was verified,
    // and a later apply mints a new handoff id, so it can never match again.
    close_fence(paths)?;
    let mut done = journal.clone();
    advance(paths, &mut done, Step::Released)?;
    Ok(())
}

fn outcome(
    state: &'static str,
    generation: String,
    journal: &Journal,
    step: Step,
    detail: String,
) -> ReplayOutcome {
    ReplayOutcome {
        state,
        generation,
        previous: journal.prev_generation.clone(),
        step: step.name().to_string(),
        attempt: None,
        reason: String::new(),
        detail,
    }
}

/// Resolve what an interrupted handoff left behind (WS1a §5).
///
/// - no fence and no journal: nothing was in flight, nothing is touched;
/// - fence before the rename: the previous generation stands, fence cleared;
/// - rename without a healthy record: the candidate is counted (once per boot
///   id) and the fence stays held for the healthcheck;
/// - rename with a matching healthy record: the handoff commits;
/// - anything the journal cannot explain: exit 18 naming the step.
pub fn replay(paths: &Paths) -> Result<ReplayOutcome> {
    let Some(journal) = load_journal(paths)? else {
        return Ok(ReplayOutcome {
            state: "idle",
            generation: String::new(),
            previous: String::new(),
            step: "none".to_string(),
            attempt: None,
            reason: String::new(),
            detail: "no upgrade journal".to_string(),
        });
    };
    let observed = journal.step;
    if !fence_held(paths) {
        return Ok(ReplayOutcome {
            state: "idle",
            generation: journal.generation.clone(),
            previous: journal.prev_generation.clone(),
            step: observed.name().to_string(),
            attempt: None,
            reason: String::new(),
            detail: "no upgrade fence; the selector is the truth".to_string(),
        });
    }
    match observed {
        Step::Fence | Step::Drained => {
            let mut done = journal.clone();
            close_fence(paths)?;
            advance(paths, &mut done, Step::Released)?;
            let current = manager::read_current(paths)?;
            Ok(outcome(
                "previous",
                current.unwrap_or_else(|| FACTORY.to_string()),
                &done,
                observed,
                format!(
                    "the handoff was interrupted at {} and the selector never moved",
                    observed.name()
                ),
            ))
        }
        Step::RenameIntent => {
            // The intent is durable, the rename may or may not have happened:
            // the selector decides which side of the window this is.
            let current = manager::read_current(paths)?;
            let prev = selector(&journal.prev_generation);
            if current.as_deref() == Some(journal.generation.as_str()) {
                renamed(paths, journal)
            } else if current == prev {
                let mut done = journal.clone();
                close_fence(paths)?;
                advance(paths, &mut done, Step::Released)?;
                Ok(outcome(
                    "previous",
                    current.unwrap_or_else(|| FACTORY.to_string()),
                    &done,
                    observed,
                    "the rename-intent never reached the selector".to_string(),
                ))
            } else {
                Err(refused(
                    "journal-replay",
                    format!(
                        "step {} cannot be resolved: the selector names {} and the journal expects \
                         {} or {}",
                        observed.name(),
                        match &current {
                            Some(id) => id.as_str(),
                            None => "the factory tree",
                        },
                        if journal.prev_generation.is_empty() {
                            "the factory tree"
                        } else {
                            journal.prev_generation.as_str()
                        },
                        journal.generation
                    ),
                ))
            }
        }
        Step::Renamed => renamed(paths, journal),
        Step::Released => {
            close_fence(paths)?;
            Ok(outcome(
                "idle",
                journal.generation.clone(),
                &journal,
                observed,
                "the journal is released; a stale fence was cleared".to_string(),
            ))
        }
    }
}

/// The selector moved and the fence is still held: commit, count, or revert.
fn renamed(paths: &Paths, journal: Journal) -> Result<ReplayOutcome> {
    let candidate = paths.manager_generation(&journal.generation);
    let verified = manager::validate_generation_id(&journal.generation).is_ok()
        && manager::verify_generation(&candidate).is_ok();
    if !verified {
        // The candidate is gone or no longer verifies: the previous generation
        // (or the factory tree) stands, and the reason is recorded.
        let reason = format!(
            "generation {} does not verify after the rename",
            journal.generation
        );
        let attempts = attempts_for(paths, &journal.generation);
        let target = fall_back(paths, &journal, reason.clone(), attempts, true)?;
        let mut out = outcome("reverted", target, &journal, Step::Renamed, reason.clone());
        out.reason = reason;
        return Ok(out);
    }
    if let Some(record) = load_health(paths) {
        let matches = record.generation == journal.generation
            && record.handoff_id == journal.handoff_id
            && record.verdict == VERDICT_HEALTHY;
        if matches {
            let generation = journal.generation.clone();
            commit(paths, &journal)?;
            return Ok(outcome(
                "committed",
                generation,
                &journal,
                Step::Renamed,
                "a healthy record matches the handoff".to_string(),
            ));
        }
    }
    // No matching healthy record: this boot is an attempt at the candidate. The
    // fence stays held, because the healthcheck must still verify it.
    let attempt = record_attempt(paths, &journal.generation)?;
    if attempt.attempts >= ATTEMPT_LIMIT {
        let reason = format!(
            "generation {} never reported healthy after {} attempts",
            journal.generation, attempt.attempts
        );
        let target = fall_back(paths, &journal, reason.clone(), attempt.attempts, false)?;
        let mut out = outcome("reverted", target, &journal, Step::Renamed, reason.clone());
        out.reason = reason;
        out.attempt = Some(attempt);
        return Ok(out);
    }
    let mut out = outcome(
        "candidate",
        journal.generation.clone(),
        &journal,
        Step::Renamed,
        "the handoff awaits its healthcheck; the fence stays held".to_string(),
    );
    out.attempt = Some(attempt);
    Ok(out)
}

/// `self apply`: publish, fence, drain, rename, and leave the fence held for the
/// healthcheck. The caller holds the mutation lock for the whole switch and
/// must drop it before [`restart`] touches systemd.
pub fn apply(guard: &MutationGuard<'_>, candidate: &Path) -> Result<ApplyOutcome> {
    let paths = guard.paths();
    if fence_held(paths) {
        return Err(refused(
            "fence-held",
            format!(
                "an upgrade fence is already held ({}); run `{REPAIR_COMMAND}` before another \
                 switch",
                load_journal(paths)?
                    .map(|journal| format!(
                        "step {} to {}",
                        journal.step.name(),
                        journal.generation
                    ))
                    .unwrap_or_else(|| "no journal".to_string())
            ),
        ));
    }
    let published = manager::publish(paths, candidate)?;
    let previous = published.previous.clone().unwrap_or_default();
    let mut journal = Journal {
        schema: 1,
        step: Step::Fence,
        generation: published.generation.clone(),
        prev_generation: previous.clone(),
        boot_id: paths.boot_id(),
        handoff_id: mint_handoff_id(),
        updated_at: now_epoch(),
    };
    // Journal first: a fence that names no handoff would be unresolvable.
    save_journal(paths, &journal)?;
    open_fence(paths, &journal)?;
    // A new, verified handoff supersedes the last revert's reason: the owner
    // has already acted on it. A cleanup failure is reported, never fatal: the
    // record can no longer block this handoff.
    if let Err(error) = clear_degraded(paths) {
        eprintln!("warning: the previous revert reason was not cleared: {error:#}");
    }

    // Drain: no queued or running mutating job may straddle the rename. The
    // guard is held, so no new job can be accepted between here and the
    // rename. The published tree is removed again: nothing names it, and
    // leaving it would block the same candidate from being applied later.
    if let Some(job) = Job::active(paths)? {
        close_fence(paths)?;
        advance(paths, &mut journal, Step::Released)?;
        let _ = fs::remove_dir_all(&published.dir);
        return Err(blocked(
            "jobs-pending",
            format!(
                "job {} is {}; drain it before switching the manager",
                job.id, job.status
            ),
        ));
    }
    advance(paths, &mut journal, Step::Drained)?;

    advance(paths, &mut journal, Step::RenameIntent)?;
    if let Err(error) = manager::switch_current(paths, &published.generation) {
        // The rename is atomic, so a failure means the selector never moved:
        // nothing names the published tree, and a retry must not trip over it.
        close_fence(paths)?;
        advance(paths, &mut journal, Step::Released)?;
        let _ = fs::remove_dir_all(&published.dir);
        return Err(error);
    }
    // From here the selector already names the candidate: a failed journal
    // write leaves `rename-intent` on disk, which replay resolves by reading
    // the selector, so the fence stays held either way.
    advance(paths, &mut journal, Step::Renamed)?;
    Ok(ApplyOutcome {
        generation: published.generation,
        previous,
        dir: published.dir.display().to_string(),
        bins: published.bins,
        units: published.units,
        handoff_id: journal.handoff_id,
        fence: "held",
        restart: "pending".to_string(),
        attempt_limit: ATTEMPT_LIMIT,
    })
}

/// Restart the fixed units onto the new selector. Only ever called after the
/// mutation lock is released: a restart must never wait on a lock a dying
/// process still holds.
pub fn restart(_paths: &Paths) -> Result<String> {
    if std::env::var_os("SCOURGE_NO_SYSTEMD").is_some() {
        return Ok("skipped".to_string());
    }
    let systemctl = std::env::var_os("SCOURGE_SYSTEMCTL")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("systemctl"));
    let run = |args: &[&str]| -> Result<()> {
        let status = std::process::Command::new(&systemctl)
            .args(args)
            // Keep the manager's own stdout clean: `self apply --json` must
            // stay parseable even when systemctl warns or prints.
            .stdout(Stdio::null())
            .status()
            .with_context(|| {
                format!(
                    "cannot run {} {}",
                    systemctl.display(),
                    args.join(" ")
                )
            })?;
        if !status.success() {
            return Err(blocked(
                "restart-failed",
                format!("{} {} failed ({status})", systemctl.display(), args.join(" ")),
            ));
        }
        Ok(())
    };
    run(&["daemon-reload"])?;
    // Only restart units this image actually installs. The toctou image ships
    // five manager units and no logd/micomd; `systemctl restart` on an absent
    // unit fails *after* the selector has already moved. `systemctl cat` tells
    // us whether a unit exists without starting it.
    let installed = |unit: &str| -> Result<bool> {
        // `systemctl cat` prints the unit file. Capture and discard it (and
        // disable the pager): a live interactive apply would otherwise page
        // after the selector moved, and `--json` output would be prefixed
        // with unit text.
        let status = std::process::Command::new(&systemctl)
            .args(["--no-pager", "cat", unit])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .with_context(|| format!("cannot run {} cat {unit}", systemctl.display()))?;
        Ok(status.success())
    };
    let mut present = Vec::new();
    for unit in RESTART_UNITS {
        if installed(unit)? {
            present.push(*unit);
        }
    }
    let restart_result = if present.is_empty() {
        Ok(())
    } else {
        let mut args = vec!["restart"];
        args.extend(present);
        run(&args)
    };
    // Start the probe once the units are back. It is never in RESTART_UNITS
    // (no recursion: the healthcheck must not be restarted by the switch that
    // it judges), and starting an already-active unit is a no-op, so a second
    // apply inside one boot cannot stack probes. A restart failure must not
    // skip the probe: the selector already moved, and the probe is what
    // observes and eventually reverts the handoff. The error is still
    // returned after the probe has been started.
    if let Err(error) = run(&["start", HEALTHCHECK_UNIT]) {
        eprintln!(
            "warning: {HEALTHCHECK_UNIT} was not started; the handoff stays fenced until the \
             next boot probe: {error:#}"
        );
    }
    restart_result?;
    Ok("restarted".to_string())
}

/// The selected generation's daemon binary, or the factory's when the
/// selector falls back. `/proc/<pid>/exe` is compared by canonical path.
fn generation_binary(paths: &Paths, generation: &str) -> PathBuf {
    if generation == FACTORY {
        manager::factory_root(paths).join("bin").join("scourged")
    } else {
        paths.manager_generation(generation).join("bin").join("scourged")
    }
}

/// Ask the manager's loopback `/health` for a 200 with `ok: true`.
fn daemon_health(bind: &str) -> Result<()> {
    let address: SocketAddr = bind
        .parse()
        .with_context(|| format!("invalid healthcheck bind {bind:?}"))?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
        .with_context(|| format!("the manager is not listening at {bind}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("malformed HTTP response from {bind}"))?;
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 200 ") {
        anyhow::bail!("the manager /health at {bind} returned {status:?}");
    }
    let document: serde_json::Value = serde_json::from_str(body.trim())
        .with_context(|| format!("the manager /health at {bind} is not JSON"))?;
    if document.get("ok").and_then(|value| value.as_bool()) != Some(true) {
        anyhow::bail!("the manager /health at {bind} is not ok: {}", body.trim());
    }
    Ok(())
}

/// The pid holding a LISTEN socket on `port` (IPv4 loopback table).
fn listener_pid(port: u16) -> Result<u32> {
    let table = fs::read_to_string("/proc/net/tcp").context("cannot read /proc/net/tcp")?;
    let suffix = format!(":{port:04X}");
    let mut inode = None;
    for line in table.lines().skip(1) {
        let columns: Vec<&str> = line.split_whitespace().collect();
        if columns.len() < 10 || columns[1].to_ascii_uppercase().ends_with(&suffix) {
            if columns.len() >= 10 && columns[3] == "0A" {
                inode = Some(columns[9].to_string());
                break;
            }
        }
    }
    let inode = inode.ok_or_else(|| anyhow::anyhow!("no LISTEN socket on port {port}"))?;
    let needle = format!("socket:[{inode}]");
    for entry in fs::read_dir("/proc").context("cannot read /proc")? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let fds = match fs::read_dir(entry.path().join("fd")) {
            Ok(fds) => fds,
            Err(_) => continue,
        };
        for fd in fds.flatten() {
            if let Ok(target) = fs::read_link(fd.path()) {
                if target.to_string_lossy() == needle {
                    return name.parse().context("listener pid is not numeric");
                }
            }
        }
    }
    anyhow::bail!("inode {inode} on port {port} has no owning process")
}

/// The process serving `port` must be `expected`, not the factory or an old
/// generation that never stopped.
fn serving_process_is(port: u16, expected: &Path) -> Result<()> {
    let expected = fs::canonicalize(expected)
        .with_context(|| format!("cannot resolve {}", expected.display()))?;
    let pid = listener_pid(port)?;
    let exe = fs::read_link(format!("/proc/{pid}/exe"))
        .with_context(|| format!("cannot read /proc/{pid}/exe"))?;
    if exe != expected {
        anyhow::bail!(
            "the daemon serving port {port} is {} (pid {pid}), not {}",
            exe.display(),
            expected.display()
        );
    }
    Ok(())
}

fn daemon_serving(paths: &Paths, generation: &str, bind: &str) -> Result<()> {
    daemon_health(bind)?;
    let port = bind
        .parse::<SocketAddr>()
        .with_context(|| format!("invalid healthcheck bind {bind:?}"))?
        .port();
    serving_process_is(port, &generation_binary(paths, generation))
}

/// The healthcheck: the only writer of a healthy record, and the only caller
/// that releases a fence after a rename. A 200 counts only when the probe's
/// generation is the selector's target and the journal's handoff.
pub fn healthcheck(guard: &MutationGuard<'_>,
                   daemon_probe: bool) -> Result<HealthOutcome> {
    let paths = guard.paths();
    let probe = probe(paths)?;
    let Some(journal) = load_journal(paths)? else {
        return Ok(HealthOutcome {
            committed: false,
            reverted: false,
            generation: probe.generation,
            step: probe.step,
            attempt: None,
            reason: "no upgrade journal".to_string(),
        });
    };
    if journal.step != Step::Renamed {
        return Ok(HealthOutcome {
            committed: false,
            reverted: false,
            generation: journal.generation,
            step: journal.step.name().to_string(),
            attempt: None,
            reason: format!(
                "the handoff is at {}; only a renamed handoff is awaiting health",
                journal.step.name()
            ),
        });
    }
    let target = manager::read_current(paths)?;
    let mut mismatch = if !probe.ready {
        format!(
            "the readiness probe is not ready: {}",
            if probe.reason.is_empty() {
                "the selected tree does not verify"
            } else {
                probe.reason.as_str()
            }
        )
    } else if target.as_deref() != Some(journal.generation.as_str()) {
        format!(
            "the selector names {} but the handoff is {}",
            target.unwrap_or_else(|| FACTORY.to_string()),
            journal.generation
        )
    } else if probe.generation != journal.generation {
        format!(
            "the probe reported {} but the handoff is {}",
            probe.generation, journal.generation
        )
    } else {
        String::new()
    };
    // A verified selector is not a working handoff: the daemon that serves the
    // control port must be the candidate, or a hashed-but-dead tree could
    // commit and then evade the three-strike rollback. The unit's boot probe
    // turns this on; disposable roots (SCOURGE_NO_SYSTEMD) turn it off.
    if mismatch.is_empty() && daemon_probe {
        let bind = std::env::var("SCOURGE_HEALTHCHECK_BIND")
            .unwrap_or_else(|_| "127.0.0.1:8094".to_string());
        if let Err(error) = daemon_serving(paths, &journal.generation, &bind) {
            mismatch = format!("the candidate daemon is not serving: {error:#}");
        }
    }
    if mismatch.is_empty() {
        save_health(
            paths,
            &HealthRecord {
                schema: 1,
                generation: journal.generation.clone(),
                handoff_id: journal.handoff_id.clone(),
                boot_id: paths.boot_id(),
                verdict: VERDICT_HEALTHY.to_string(),
                checked_at: now_epoch(),
            },
        )?;
        commit(paths, &journal)?;
        return Ok(HealthOutcome {
            committed: true,
            reverted: false,
            generation: journal.generation,
            step: Step::Released.name().to_string(),
            attempt: None,
            reason: String::new(),
        });
    }
    // Not healthy: this boot spends an attempt, and the third one reverts.
    let attempt = record_attempt(paths, &journal.generation)?;
    if attempt.attempts >= ATTEMPT_LIMIT {
        let reason = format!(
            "{mismatch}; generation {} never reported healthy after {} attempts",
            journal.generation, attempt.attempts
        );
        let target = fall_back(paths, &journal, reason.clone(), attempt.attempts, false)?;
        return Ok(HealthOutcome {
            committed: false,
            reverted: true,
            generation: target,
            step: Step::Released.name().to_string(),
            attempt: Some(attempt),
            reason,
        });
    }
    Ok(HealthOutcome {
        committed: false,
        reverted: false,
        generation: journal.generation,
        step: journal.step.name().to_string(),
        attempt: Some(attempt),
        reason: mismatch,
    })
}

/// The boot probe with a readiness clock (WS1a §4): poll [`healthcheck`] until
/// it commits or reverts, or until `budget` is spent. A restart that takes most
/// of the budget is therefore fine — the probe is what waits, not the unit.
///
/// The mutation lock is taken per poll and released before sleeping: a probe
/// that held the lock for 120 s would block the very `recover`/`self status`
/// calls the owner needs while it waits. `budget` of zero is one probe, which
/// is what every caller that just wants today's answer passes.
pub fn healthcheck_wait(paths: &Paths, budget: Duration, interval: Duration,
                        daemon_probe: bool) -> Result<HealthOutcome> {
    // A budget is a clock, not a lease: clamp it so an absurd value cannot
    // overflow the deadline, and so a unit can never outlive its own
    // `TimeoutStartSec` by an unbounded margin.
    let budget = budget.min(Duration::from_secs(3600));
    let deadline = Instant::now() + budget;
    let interval = interval.max(Duration::from_millis(1));
    loop {
        let outcome = {
            let guard = MutationGuard::acquire_selector(paths, "self-healthcheck")?;
            healthcheck(&guard, daemon_probe)?
        };
        // An idle boot has nothing to wait for: no journal, or a handoff that
        // is not awaiting health. Waiting out the budget there would make every
        // ordinary boot pay 120 s for an answer that is already final.
        if outcome.committed || outcome.reverted || outcome.is_idle() {
            return Ok(outcome);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(outcome);
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(interval.min(remaining));
    }
}

/// Give up on the selection and put the factory tree back (the rollback unit's
/// entry point). This is deliberately *not* [`replay`]: a replay resolves a
/// torn handoff the way the journal says, which can commit a healthy candidate;
/// an explicit rollback is the owner (or the boot probe) saying the selection
/// must go, so the selector is dropped and the reason kept.
///
/// The fence is cleared first, at the step the journal records, so the record
/// left behind is one [`replay`] can read as released. The failed generation's
/// counters are cleared and no other generation's are touched.
pub fn revert_to_factory(guard: &MutationGuard<'_>, reason: &str) -> Result<RevertOutcome> {
    let paths = guard.paths();
    let reason = if reason.trim().is_empty() {
        REVERT_REASON.to_string()
    } else {
        reason.trim().to_string()
    };
    let journal = load_journal(paths)?;
    let step = journal
        .as_ref()
        .map(|j| j.step.name().to_string())
        .unwrap_or_else(|| "none".to_string());
    let held = fence_held(paths);
    if held {
        if let Some(mut done) = journal.clone() {
            close_fence(paths)?;
            advance(paths, &mut done, Step::Released)?;
        } else {
            // A fence with no journal still blocks mutations; clear exactly
            // that, and name nothing.
            close_fence(paths)?;
        }
    }
    let selected = manager::read_current(paths)?;
    // An explicit rollback means the factory tree must run. The *reason* names
    // the handoff that was in flight when one was (that is the generation the
    // probe gave up on), and the selection otherwise. A fence before the rename
    // therefore names the candidate that never ran, not the healthy generation
    // the selector still points at.
    let generation = if held {
        journal
            .as_ref()
            .map(|j| j.generation.clone())
            .filter(|id| !id.is_empty())
    } else {
        selected.clone()
    };
    let gave_up = selected.is_some() || held;
    let generation = generation.unwrap_or_default();
    let attempts = if generation.is_empty() {
        0
    } else {
        attempts_for(paths, &generation)
    };
    clear_health(paths);
    if !gave_up {
        // Already on the factory tree with no handoff in flight: report the
        // record that is there, never rewrite it under a different clock.
        let existing = load_degraded(paths);
        return Ok(RevertOutcome {
            state: "already-factory",
            generation: existing
                .as_ref()
                .map(|record| record.generation.clone())
                .unwrap_or_default(),
            reason: existing
                .as_ref()
                .map(|record| record.reason.clone())
                .unwrap_or_default(),
            step,
            attempts,
        });
    }
    manager::drop_current(paths)?;
    if !generation.is_empty() {
        save_degraded(
            paths,
            &Degraded {
                schema: 1,
                generation: generation.clone(),
                reason: reason.clone(),
                boot_id: paths.boot_id(),
                attempts,
                at: now_epoch(),
            },
        )?;
        clear_attempts(paths, &generation)?;
    }
    Ok(RevertOutcome {
        state: "reverted",
        generation,
        reason,
        step,
        attempts,
    })
}

#[cfg(test)]
mod daemon_probe_tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn serve_once(listener: TcpListener, status: &'static str, body: &'static str) {
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 512];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.0 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
    }

    #[test]
    fn health_requires_a_200_and_ok_true() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        serve_once(listener, "200 OK", "{\"ok\":true}");
        daemon_health(&address.to_string()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        serve_once(listener, "200 OK", "{\"ok\":false}");
        assert!(daemon_health(&address.to_string()).is_err());
    }

    #[test]
    fn a_closed_port_is_not_serving() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        assert!(daemon_health(&address.to_string()).is_err());
    }

    #[test]
    fn the_serving_process_must_be_the_generation_binary() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let tmp = std::env::temp_dir().join(format!(
            "scourge-daemon-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let expected = tmp.join("scourged");
        std::os::unix::fs::symlink("/proc/self/exe", &expected).unwrap();
        // The listener belongs to this test process, so its exe is the
        // test binary: the symlink resolves to it and a different binary
        // is refused.
        serving_process_is(port, &expected).unwrap();
        assert!(serving_process_is(port, Path::new("/bin/true")).is_err());
        let _ = fs::remove_dir_all(&tmp);
    }
}
