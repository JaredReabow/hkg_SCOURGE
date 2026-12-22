// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Receipt-scoped runtime service control for `POST /service`.
//!
//! The installed receipt is the only authority; the caller never supplies a
//! path. Start needs the unit in `services`, an exact installed unit file, a
//! matching `service_specs` entry with `runtime_control: true`, a manifest-
//! installed receipt, a fresh Park and an undrifted receipt. Stop needs an
//! exact installed unit file too, so a manifest update that drops the spec
//! cannot revoke it, while an adopted (manifest-less) receipt gets no
//! `/service` surface at all. A bare `services` name is never Stop authority:
//! `validate_services` still suffix-matches, so a declared name without an
//! exact owned record could name a unit the package never installed. Stop is
//! not Park-gated but still needs the receipt, the mutation guard and systemd.
//!
//! Every call runs under one absolute deadline. `systemctl --no-block` queues
//! the action, `is-active` is polled, and a deadline that arrives first is
//! reported as "not confirmed" — never as a failed action and never as
//! systemd's own 90 s wait.

use crate::state::{Installed, Paths};
use crate::transaction::{Cmd, Engine, Observation};
use crate::util::{append_bounded, atomic_write, now_epoch};
use crate::vehicle;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::{Duration, Instant};

/// The whole action's bound, comfortably under the page's 20 s request.
pub const DEFAULT_CONFIRM: Duration = Duration::from_secs(10);
pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(200);
/// `is-enabled` is reported, never gating, so it gets its own short budget.
pub const ENABLED_PROBE: Duration = Duration::from_secs(1);
pub const STATE_FORMAT: &str = "scourge-service-state-v1";
const AUDIT_MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
}

impl Action {
    pub fn parse(value: &str) -> Option<Action> {
        match value {
            "start" => Some(Action::Start),
            "stop" => Some(Action::Stop),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Action::Start => "start",
            Action::Stop => "stop",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub id: String,
    pub action: Action,
    /// Explicit unit, only accepted when the receipt resolves it exactly.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub confirm: Duration,
    pub interval: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            confirm: DEFAULT_CONFIRM,
            interval: DEFAULT_INTERVAL,
        }
    }
}

/// A successful 200 body. `active`/`enabled` are observations, omitted when
/// no probe answered; `changed` is false for a no-op and when the post-action
/// observation never landed.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub ok: bool,
    pub id: String,
    pub unit: String,
    pub action: String,
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub parked: bool,
    pub updated: u64,
}

/// Last observation, written from the first action attempt onward. It is an
/// audit trail, not recovery state: a write failure is logged, never turned
/// into a different verdict.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StateRecord {
    format: String,
    id: String,
    unit: String,
    action: String,
    ok: bool,
    code: String,
    changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    parked: bool,
    updated: u64,
}

/// Every `/service` failure the route itself can emit. The guard's
/// `transaction-pending`/`recovery-required` and the origin refusal keep their
/// own emitters in `scourged`.
#[derive(Debug)]
pub enum Refusal {
    BadRequest(String),
    ApprovalRequired,
    UnknownPackage(String),
    RuntimeControlDenied(String),
    UnitMismatch { id: String, unit: String },
    UnitRequired(String),
    ParkRequired(String),
    Integrity { id: String, drift: Vec<String> },
    /// Removal's fail-closed running-unit answer (`POST /remove`).
    UnitRunning { unit: String, detail: String },
    StartFailed { unit: String },
    StopFailed { unit: String },
    StartTimeout { unit: String },
    StopTimeout { unit: String },
    SystemdUnavailable(String),
    Internal(String),
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::BadRequest(_) | Refusal::UnitRequired(_) => 400,
            Refusal::ApprovalRequired
            | Refusal::RuntimeControlDenied(_)
            | Refusal::UnitMismatch { .. }
            | Refusal::ParkRequired(_) => 403,
            Refusal::UnknownPackage(_) => 404,
            Refusal::Integrity { .. } | Refusal::UnitRunning { .. } => 409,
            Refusal::StartFailed { .. }
            | Refusal::StopFailed { .. }
            | Refusal::StartTimeout { .. }
            | Refusal::StopTimeout { .. }
            | Refusal::SystemdUnavailable(_) => 503,
            Refusal::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Refusal::BadRequest(_) => "bad_request",
            Refusal::ApprovalRequired => "approval_required",
            Refusal::UnknownPackage(_) => "unknown_package",
            Refusal::RuntimeControlDenied(_) => "runtime_control_denied",
            Refusal::UnitMismatch { .. } => "unit_mismatch",
            Refusal::UnitRequired(_) => "unit_required",
            Refusal::ParkRequired(_) => "park_required",
            Refusal::Integrity { .. } => "integrity_failed",
            Refusal::UnitRunning { .. } => "unit_running",
            Refusal::StartFailed { .. } => "service_start_failed",
            Refusal::StopFailed { .. } => "service_stop_failed",
            Refusal::StartTimeout { .. } => "service_start_timeout",
            Refusal::StopTimeout { .. } => "service_stop_timeout",
            Refusal::SystemdUnavailable(_) => "systemd_unavailable",
            Refusal::Internal(_) => "internal_error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Refusal::BadRequest(detail) => detail.clone(),
            Refusal::ApprovalRequired => "explicit approval is required".into(),
            Refusal::UnknownPackage(id) => format!("no package {id} is installed"),
            Refusal::RuntimeControlDenied(id) => {
                format!("{id} is not granted runtime control of a service")
            }
            Refusal::UnitMismatch { id, unit } if unit.is_empty() => {
                format!("{id} installs no controllable unit")
            }
            Refusal::UnitMismatch { id, unit } => {
                format!("{unit} is not an installed, granted unit of {id}")
            }
            Refusal::UnitRequired(id) => {
                format!("{id} grants more than one unit; name one with `unit`")
            }
            Refusal::ParkRequired(detail) => detail.clone(),
            Refusal::Integrity { id, drift } => {
                format!("{id} has drifted: {}", drift.join("; "))
            }
            Refusal::UnitRunning { unit, detail } => {
                format!("{unit} is still running or its stop was not confirmed ({detail})")
            }
            Refusal::StartFailed { unit } => {
                format!("systemctl --no-block start {unit} exited non-zero")
            }
            Refusal::StopFailed { unit } => {
                format!("systemctl --no-block stop {unit} exited non-zero")
            }
            Refusal::StartTimeout { unit } => format!(
                "start of {unit} was not confirmed within the deadline (it may still be activating)"
            ),
            Refusal::StopTimeout { unit } => format!(
                "stop of {unit} was not confirmed within the deadline (it may still be deactivating)"
            ),
            Refusal::SystemdUnavailable(detail) => detail.clone(),
            Refusal::Internal(detail) => detail.clone(),
        }
    }

    /// The exact error body, for every `/service` refusal.
    pub fn response(&self) -> crate::http::Response {
        crate::http::Response::json(
            self.status(),
            &serde_json::json!({
                "ok": false,
                "error": self.code(),
                "message": self.message(),
            }),
        )
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for Refusal {}

/// A `bad_request` that keeps its code through `anyhow`.
pub fn bad_request(message: impl Into<String>) -> anyhow::Error {
    Refusal::BadRequest(message.into()).into()
}

/// The refusal a failed call carries, if a `/service` layer refused it.
pub fn refusal_of(error: &anyhow::Error) -> Option<&Refusal> {
    error.chain().find_map(|cause| cause.downcast_ref::<Refusal>())
}

/// A bare `*.service` name: no path, no whitespace, no options.
pub fn unit_name_is_safe(unit: &str) -> bool {
    let Some(first) = unit.chars().next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && unit.len() <= 128
        && unit.ends_with(".service")
        && !unit.contains('/')
        && !unit.contains("..")
        && unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `active | reloading` is running; `activating` and `deactivating` are not.
pub fn is_running(state: &str) -> bool {
    matches!(state, "active" | "reloading")
}

/// Strict down state for callers that must not infer down from an unknown
/// answer.
pub fn is_down(state: &str) -> bool {
    matches!(state, "inactive" | "failed")
}

/// Confirmation that a Stop or removal may treat a unit as down.
///
/// Vendor systemd 225 can report `unknown` for an inactive static unit; an
/// empty `is-active` answer is normalized to that same raw word by
/// `transaction::unit_word`. Accept it only at this Stop/removal decision
/// point, never as a Start success or as a general state classification.
/// Deadlines and every other unrecognized state remain unconfirmed, and the
/// original word is left intact for diagnostics.
pub fn is_down_for_stop(state: &str) -> bool {
    is_down(state) || state == "unknown"
}

pub fn control(paths: &Paths, engine: &Engine<'_>, req: &Request) -> Result<Outcome> {
    control_with(paths, engine, req, &Limits::default())
}

pub fn control_with(
    paths: &Paths,
    engine: &Engine<'_>,
    req: &Request,
    limits: &Limits,
) -> Result<Outcome> {
    let deadline = Instant::now() + limits.confirm;
    let mut audit = Audit::new(paths, req);
    let result = control_inner(paths, engine, req, limits, deadline, &mut audit);
    audit.finish(&result);
    result
}

fn control_inner(
    paths: &Paths,
    engine: &Engine<'_>,
    req: &Request,
    limits: &Limits,
    deadline: Instant,
    audit: &mut Audit<'_>,
) -> Result<Outcome> {
    if !Paths::id_is_safe(&req.id) {
        return Err(Refusal::BadRequest("invalid package id".into()).into());
    }
    if let Some(unit) = req.unit.as_deref() {
        if !unit_name_is_safe(unit) {
            return Err(Refusal::BadRequest("invalid unit name".into()).into());
        }
    }

    // One guard for the whole action: pending/recovery refuse before any
    // package state is read, and contention keeps the manager's existing body.
    let _guard = crate::guard::MutationGuard::acquire(paths, "service")?;

    // The AirPlay feature is unconditionally On/Off at the owner's request;
    // its runtime-control Start is not gated on a fresh Park state. Other
    // runtime-controlled packages keep the fail-closed vehicle gate.
    let airplay = req.id == "airplay" || req.id == "airplay-owner-override";
    let parked = if req.action == Action::Start && !airplay {
        match vehicle::check_park(paths) {
            Ok(status) => status.parked,
            Err(refusal) => return Err(Refusal::ParkRequired(refusal.to_string()).into()),
        }
    } else {
        vehicle::read(paths).parked
    };

    let installed = match Installed::load(paths, &req.id) {
        Ok(Some(installed)) => installed,
        Ok(None) => return Err(Refusal::UnknownPackage(req.id.clone()).into()),
        Err(error) => return Err(Refusal::Internal(format!("{error:#}")).into()),
    };
    // The audit boundary is the receipt hop: every outcome from here is
    // recorded exactly once, and nothing before it is.
    audit.arm();

    let unit = match resolve_unit(&installed, req) {
        Ok(unit) => unit,
        Err(refusal) => return Err(refusal.into()),
    };
    audit.set_unit(&unit);

    if req.action == Action::Start {
        let drift = installed
            .verify_current(paths)
            .map_err(|error| Refusal::Internal(format!("{error:#}")))?;
        if !drift.is_empty() {
            return Err(Refusal::Integrity {
                id: installed.id.clone(),
                drift,
            }
            .into());
        }
    }

    if engine.no_systemd {
        return Err(Refusal::SystemdUnavailable(
            "service control is disabled on this unit".into(),
        )
        .into());
    }

    let before = match engine.unit_state(&unit, deadline) {
        Ok(Observation::State(state)) => state,
        Ok(Observation::Deadline) => {
            return finish_timeout(paths, req, &unit, parked, None, false);
        }
        Err(error) => return Err(Refusal::SystemdUnavailable(format!("{error:#}")).into()),
    };

    let satisfied = match req.action {
        Action::Start => is_running(&before),
        Action::Stop => is_down_for_stop(&before),
    };
    if satisfied {
        let enabled = best_effort_enabled(engine, &unit);
        let outcome = Outcome {
            ok: true,
            id: req.id.clone(),
            unit: unit.clone(),
            action: req.action.as_str().into(),
            changed: false,
            active: Some(is_running(&before)),
            enabled,
            parked,
            updated: now_epoch(),
        };
        write_state(paths, &outcome, true, "");
        return Ok(outcome);
    }

    let queued = match req.action {
        Action::Start => engine.start_unit(&unit, deadline),
        Action::Stop => engine.stop_unit(&unit, deadline),
    }
    .map_err(|error| Refusal::SystemdUnavailable(format!("{error:#}")))?;

    let mut last: Option<String> = None;
    if queued != Cmd::TimedOut {
        match engine.unit_state(&unit, deadline) {
            Ok(Observation::State(state)) => last = Some(state),
            Ok(Observation::Deadline) => {}
            Err(error) => {
                return Err(Refusal::SystemdUnavailable(format!("{error:#}")).into())
            }
        }
    }
    if queued == Cmd::TimedOut {
        return finish_timeout(paths, req, &unit, parked, last, false);
    }
    if queued == Cmd::Failed {
        let active = last.as_deref().map(is_running);
        let changed = last
            .as_deref()
            .map_or(false, |state| state != before.as_str());
        write_state_fields(
            paths,
            &req.id,
            req.action,
            &unit,
            false,
            failed_code(req.action),
            changed,
            active,
            None,
            parked,
        );
        return Err(match req.action {
            Action::Start => Refusal::StartFailed { unit: unit.clone() }.into(),
            Action::Stop => Refusal::StopFailed { unit: unit.clone() }.into(),
        });
    }

    let mut reached = false;
    loop {
        if last
            .as_deref()
            .map_or(false, |state| target_state(req.action, state))
        {
            reached = true;
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep(limits.interval.min(deadline.saturating_duration_since(now)));
        match engine.unit_state(&unit, deadline) {
            Ok(Observation::State(state)) => last = Some(state),
            Ok(Observation::Deadline) => break,
            Err(error) => {
                return Err(Refusal::SystemdUnavailable(format!("{error:#}")).into())
            }
        }
    }

    let active = last.as_deref().map(is_running);
    let changed = last
        .as_deref()
        .map_or(false, |state| state != before.as_str());
    if !reached {
        return finish_timeout(paths, req, &unit, parked, last, changed);
    }

    let enabled = best_effort_enabled(engine, &unit);
    let outcome = Outcome {
        ok: true,
        id: req.id.clone(),
        unit: unit.clone(),
        action: req.action.as_str().into(),
        changed,
        active,
        enabled,
        parked,
        updated: now_epoch(),
    };
    write_state(paths, &outcome, true, "");
    Ok(outcome)
}

/// The receipt's declared units that are also exactly owned: Start's candidate
/// pool. A caller-supplied string never widens this set; it can only select an
/// exact member of it. Stop uses the exact-owned set below, so a manifest
/// update that drops `service_specs` cannot revoke Stop.
fn declared_units(installed: &Installed) -> Vec<String> {
    let mut units: Vec<String> = installed
        .services
        .iter()
        .filter(|unit| unit_name_is_safe(unit))
        .filter(|unit| unit_file_owned(installed, unit))
        .cloned()
        .collect();
    units.sort();
    units.dedup();
    units
}

/// The two systemd bases a package may install a unit file into. No `/lib`
/// convenience, no nested paths, no wants/drop-in links.
const UNIT_BASES: [&str; 2] = ["/etc/systemd/system", "/usr/lib/systemd/system"];

/// Only an installed record is proof of ownership. `remove`, `retire` and
/// `restore-replaced` records describe bytes the package no longer owns, and
/// an empty hash is not an installed file.
fn installed_record(file: &crate::state::FileRecord) -> bool {
    matches!(file.operation.as_str(), "" | "write" | "adopt") && !file.sha256.is_empty()
}

/// The safe unit name a record installs, when its destination is exactly one
/// of the two systemd bases. No prefix/suffix match and no nested path.
fn unit_from_record(file: &crate::state::FileRecord) -> Option<String> {
    if !installed_record(file) {
        return None;
    }
    UNIT_BASES.iter().find_map(|base| {
        file.destination
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|unit| unit_name_is_safe(unit))
            .map(str::to_string)
    })
}

fn unit_file_owned(installed: &Installed, unit: &str) -> bool {
    installed
        .files
        .iter()
        .any(|file| unit_from_record(file).as_deref() == Some(unit))
}

/// Exact unit files the receipt installed, independent of `services` and
/// `service_specs`.
fn owned_units(installed: &Installed) -> Vec<String> {
    let mut units: Vec<String> = installed
        .files
        .iter()
        .filter_map(unit_from_record)
        .collect();
    units.sort();
    units.dedup();
    units
}

/// Stop's authority: only exact owned unit files. An adopted/legacy-adopted
/// receipt (`manifest_sha256` empty) has no `/service` surface at all. A bare
/// `services` name is deliberately not accepted because `validate_services`
/// still suffix-matches, so a declared name without an exact owned record
/// could name a system unit this package never installed. A manifest update
/// that drops `service_specs` still cannot revoke Stop.
fn stop_units(installed: &Installed) -> Vec<String> {
    if installed.manifest_sha256.is_empty() {
        return Vec::new();
    }
    owned_units(installed)
}

/// Removal's unit set: safe declared names ∪ exact owned unit files. Adopted
/// / legacy-adopted receipts (`manifest_sha256` empty) keep their
/// `legacy_service` restore path and get no package-unit surface invented here.
pub fn removal_units(installed: &Installed) -> Vec<String> {
    if installed.manifest_sha256.is_empty() {
        return Vec::new();
    }
    let mut units: Vec<String> = installed
        .services
        .iter()
        .filter(|unit| unit_name_is_safe(unit))
        .cloned()
        .collect();
    units.extend(owned_units(installed));
    units.sort();
    units.dedup();
    units
}

/// Delete the last `/service` observation for `id`, after a successful
/// removal only. Absent (or unsafe) is a no-op; an unreadable directory/file is
/// an error the caller may log without turning a completed removal into a
/// failure.
pub fn remove_state(paths: &Paths, id: &str) -> Result<()> {
    if !Paths::id_is_safe(id) {
        return Ok(());
    }
    let path = paths.service_state_dir().join(format!("{id}.json"));
    match std::fs::remove_file(&path) {
        Ok(()) => crate::util::fsync_dir(path.parent().unwrap_or(&path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("cannot remove {}", path.display()))
        }
    }
}

fn resolve_unit(installed: &Installed, req: &Request) -> std::result::Result<String, Refusal> {
    let candidates: Vec<String> = match req.action {
        Action::Start => declared_units(installed)
            .into_iter()
            .filter(|unit| installed.runtime_control_granted(&installed.id, unit))
            .collect(),
        Action::Stop => stop_units(installed),
    };
    if candidates.is_empty() {
        return Err(match req.action {
            Action::Start => Refusal::RuntimeControlDenied(installed.id.clone()),
            Action::Stop => Refusal::UnitMismatch {
                id: installed.id.clone(),
                unit: String::new(),
            },
        });
    }
    match req.unit.as_deref() {
        Some(unit) if candidates.iter().any(|candidate| candidate == unit) => {
            Ok(unit.to_string())
        }
        Some(unit) => Err(Refusal::UnitMismatch {
            id: installed.id.clone(),
            unit: unit.to_string(),
        }),
        None if candidates.len() == 1 => Ok(candidates[0].clone()),
        None => Err(Refusal::UnitRequired(installed.id.clone())),
    }
}

fn best_effort_enabled(engine: &Engine<'_>, unit: &str) -> Option<bool> {
    engine
        .unit_enabled(unit, Instant::now() + ENABLED_PROBE)
        .ok()
        .flatten()
}

fn finish_timeout(
    paths: &Paths,
    req: &Request,
    unit: &str,
    parked: bool,
    last: Option<String>,
    changed: bool,
) -> Result<Outcome> {
    let active = last.as_deref().map(is_running);
    write_state_fields(
        paths,
        &req.id,
        req.action,
        unit,
        false,
        timeout_code(req.action),
        changed,
        active,
        None,
        parked,
    );
    Err(match req.action {
        Action::Start => Refusal::StartTimeout {
            unit: unit.to_string(),
        }
        .into(),
        Action::Stop => Refusal::StopTimeout {
            unit: unit.to_string(),
        }
        .into(),
    })
}

fn target_state(action: Action, state: &str) -> bool {
    match action {
        Action::Start => is_running(state),
        Action::Stop => is_down_for_stop(state),
    }
}

fn failed_code(action: Action) -> &'static str {
    match action {
        Action::Start => "service_start_failed",
        Action::Stop => "service_stop_failed",
    }
}

fn timeout_code(action: Action) -> &'static str {
    match action {
        Action::Start => "service_start_timeout",
        Action::Stop => "service_stop_timeout",
    }
}

fn write_state(paths: &Paths, outcome: &Outcome, ok: bool, code: &str) {
    write_state_fields(
        paths,
        &outcome.id,
        Action::parse(&outcome.action).unwrap_or(Action::Stop),
        &outcome.unit,
        ok,
        code,
        outcome.changed,
        outcome.active,
        outcome.enabled,
        outcome.parked,
    );
}

#[allow(clippy::too_many_arguments)]
fn write_state_fields(
    paths: &Paths,
    id: &str,
    action: Action,
    unit: &str,
    ok: bool,
    code: &str,
    changed: bool,
    active: Option<bool>,
    enabled: Option<bool>,
    parked: bool,
) {
    let record = StateRecord {
        format: STATE_FORMAT.into(),
        id: id.to_string(),
        unit: unit.to_string(),
        action: action.as_str().into(),
        ok,
        code: code.to_string(),
        changed,
        active,
        enabled,
        parked,
        updated: now_epoch(),
    };
    let path = paths.service_state_dir().join(format!("{id}.json"));
    let bytes = match serde_json::to_vec_pretty(&record) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("service: cannot encode {}: {error}", path.display());
            return;
        }
    };
    if let Err(error) = atomic_write(&path, &bytes, 0o600, 0, 0, None) {
        eprintln!("service: cannot write {}: {error}", path.display());
    }
}

/// Deferred audit line: created before the receipt read, armed only once a
/// receipt exists, written once at the single exit of `control_with`.
struct Audit<'a> {
    paths: &'a Paths,
    req: &'a Request,
    armed: bool,
    unit: Option<String>,
}

impl<'a> Audit<'a> {
    fn new(paths: &'a Paths, req: &'a Request) -> Audit<'a> {
        Audit {
            paths,
            req,
            armed: false,
            unit: None,
        }
    }

    fn arm(&mut self) {
        self.armed = true;
    }

    fn set_unit(&mut self, unit: &str) {
        self.unit = Some(unit.to_string());
    }

    fn finish(&self, result: &Result<Outcome>) {
        if !self.armed {
            return;
        }
        let (unit, action, word, code) = match result {
            Ok(outcome) => (
                outcome.unit.clone(),
                outcome.action.clone(),
                "ok",
                String::new(),
            ),
            Err(error) => {
                let refusal = refusal_of(error);
                let status = refusal.map(Refusal::status).unwrap_or(500);
                let code = refusal
                    .map(Refusal::code)
                    .unwrap_or("internal_error")
                    .to_string();
                let word = if status < 500 {
                    "refused"
                } else if code.ends_with("_timeout") {
                    "timeout"
                } else {
                    "failed"
                };
                (
                    self.unit
                        .clone()
                        .or_else(|| self.req.unit.clone())
                        .unwrap_or_default(),
                    self.req.action.as_str().to_string(),
                    word,
                    code,
                )
            }
        };
        let line = serde_json::json!({
            "at": now_epoch(),
            "id": self.req.id,
            "unit": unit,
            "action": action,
            "result": word,
            "code": code,
        });
        let _ = append_bounded(
            &self.paths.audit().join("service.jsonl"),
            &line.to_string(),
            AUDIT_MAX_BYTES,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::ServiceSpec;
    use crate::state::{FileRecord, Installed};
    use crate::util::sha256_bytes;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique(prefix: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "scourge-service-{prefix}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn spec(unit: &str, runtime_control: bool) -> ServiceSpec {
        ServiceSpec {
            unit: unit.into(),
            enable: false,
            start: None,
            runtime_control,
            listen: Vec::new(),
        }
    }

    /// A manifest-installed receipt that owns `unit` at the canonical `/etc`
    /// base and, optionally, records it in `services` and `service_specs`.
    fn receipt(
        paths: &Paths,
        id: &str,
        unit: &str,
        runtime_control: bool,
        declared: bool,
        spec_present: bool,
    ) -> Installed {
        let destination = format!("/etc/systemd/system/{unit}");
        let body = format!("[Unit]\nDescription={id}\n");
        receipt_with_files(
            paths,
            id,
            unit,
            runtime_control,
            declared,
            spec_present,
            &[(destination, body, "write", true)],
        )
    }

    /// A receipt with an explicit file set. `operation` is the receipt's own
    /// bookkeeping; only installed operations carry a hash.
    fn receipt_with_files(
        paths: &Paths,
        id: &str,
        unit: &str,
        runtime_control: bool,
        declared: bool,
        spec_present: bool,
        files: &[(String, String, &str, bool)],
    ) -> Installed {
        let mut records = Vec::new();
        for (destination, body, operation, write) in files {
            let installed = matches!(*operation, "" | "write" | "adopt");
            if installed && *write {
                let host = paths.host(destination).unwrap();
                fs::create_dir_all(host.parent().unwrap()).unwrap();
                fs::write(&host, body).unwrap();
            }
            records.push(FileRecord {
                destination: destination.clone(),
                sha256: if installed {
                    sha256_bytes(body.as_bytes())
                } else {
                    String::new()
                },
                operation: (*operation).into(),
                prior_sha256: None,
                backup: None,
            });
        }
        Installed {
            id: id.into(),
            version: "1.0.0".into(),
            display_name: String::new(),
            manifest_sha256: format!("manifest-{id}"),
            provenance: "manager".into(),
            trust: "manager".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: records,
            operations: Vec::new(),
            services: if declared { vec![unit.into()] } else { Vec::new() },
            service_specs: if spec_present {
                vec![spec(unit, runtime_control)]
            } else {
                Vec::new()
            },
            data: Vec::new(),
            micom: Vec::new(),
            lineage: format!("scourge.{id}"),
            class: "app".into(),
            scope: "package".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: Vec::new(),
            legacy_id: String::new(),
            adoption_backup: None,
            replaced_receipts: Vec::new(),
            replaced_service_states: Vec::new(),
            owner_links: Vec::new(),
            legacy_service: None,
            legacy_service_active: false,
            legacy_service_enabled: None,
            source: None,
            migration: None,
        }
    }

    fn park(paths: &Paths) {
        fs::write(
            vehicle::vehicle_path(paths),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
    }

    fn unpark(paths: &Paths) {
        fs::write(
            vehicle::vehicle_path(paths),
            r#"{"gear":"D","known":true,"age_ms":0}"#,
        )
        .unwrap();
    }

    /// A fake `systemctl`; `mode` selects state and action behavior.
    fn fake_systemctl(root: &Path, mode: &str) -> PathBuf {
        let script = r#"#!/bin/sh
echo "$*" >> "__DIR__/calls.log"
case "$1" in
  is-active)
    case "__MODE__" in
      hang-probe) sleep 5;;
    esac
    state=$(cat "__DIR__/unit-state" 2>/dev/null || echo inactive)
    case "__MODE__" in
      unknown) state=unknown;;
      empty) state=;;
    esac
    echo "$state"
    case "$state" in inactive|failed|unknown) exit 3;; *) exit 0;; esac
    ;;
  is-enabled)
    echo disabled
    exit 1
    ;;
  --no-block)
    case "$2" in
      start)
        case "__MODE__" in
          stuck|unknown|empty|hang-probe|stop-unknown|stop-empty) exit 0;;
          slow) sleep 5; exit 0;;
          fail) exit 1;;
          *) echo active > "__DIR__/unit-state"; exit 0;;
        esac
        ;;
      stop)
        case "__MODE__" in
          stop-unknown) echo unknown > "__DIR__/unit-state"; exit 0;;
          stop-empty) : > "__DIR__/unit-state"; exit 0;;
          *) echo inactive > "__DIR__/unit-state"; exit 0;;
        esac
        ;;
    esac
    ;;
esac
exit 0
"#
        .replace("__DIR__", &root.to_string_lossy())
        .replace("__MODE__", mode);
        let path = root.join(format!("systemctl-{mode}"));
        fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn engine<'a>(paths: &'a Paths, script: &Path) -> Engine<'a> {
        let mut engine = Engine::for_test(paths);
        engine.no_systemd = false;
        engine.systemctl = script.to_path_buf();
        engine
    }

    fn limits() -> Limits {
        Limits {
            confirm: Duration::from_millis(300),
            interval: Duration::from_millis(20),
        }
    }

    fn audit_lines(paths: &Paths) -> Vec<String> {
        let path = paths.audit().join("service.jsonl");
        match fs::read_to_string(path) {
            Ok(text) => text.lines().map(str::to_string).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn state_path(paths: &Paths, id: &str) -> PathBuf {
        paths.service_state_dir().join(format!("{id}.json"))
    }

    fn start(id: &str) -> Request {
        Request {
            id: id.into(),
            action: Action::Start,
            unit: None,
        }
    }

    fn stop(id: &str) -> Request {
        Request {
            id: id.into(),
            action: Action::Stop,
            unit: None,
        }
    }

    #[test]
    fn unit_names_are_bare_service_names() {
        assert!(unit_name_is_safe("airplay-receiver.service"));
        assert!(unit_name_is_safe("demo2.service"));
        assert!(!unit_name_is_safe(""));
        assert!(!unit_name_is_safe("demo"));
        assert!(!unit_name_is_safe("../demo.service"));
        assert!(!unit_name_is_safe("/etc/systemd/system/demo.service"));
        assert!(!unit_name_is_safe("demo.service --now"));
        assert!(!unit_name_is_safe("demo..service"));
        assert!(!unit_name_is_safe("--now.service"));
        // D5: templates/instances are out, and the first character must be
        // ASCII alphanumeric (no `.service`, `_foo`, or `getty@tty1`).
        assert!(!unit_name_is_safe("getty@tty1.service"));
        assert!(!unit_name_is_safe("x@1.service"));
        assert!(!unit_name_is_safe("x@.service"));
        assert!(!unit_name_is_safe(".service"));
        assert!(!unit_name_is_safe("_foo.service"));
        assert!(!unit_name_is_safe("-foo.service"));
        assert_eq!(Action::parse("start"), Some(Action::Start));
        assert_eq!(Action::parse("stop"), Some(Action::Stop));
        assert_eq!(Action::parse("restart"), None);
    }

    #[test]
    fn unknown_package_is_404_without_audit_or_state() {
        let root = unique("unknown");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("nope"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 404);
        assert_eq!(refusal.code(), "unknown_package");
        assert!(audit_lines(&paths).is_empty());
        assert!(!state_path(&paths, "nope").exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn old_receipt_can_stop_but_not_start() {
        let root = unique("no-grant");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        // Old receipt: services only, no service_specs.
        receipt(&paths, "airplay", "airplay-receiver.service", false, true, false)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 403);
        assert_eq!(refusal.code(), "runtime_control_denied");
        assert_eq!(audit_lines(&paths).len(), 1, "the receipt hop is audited");
        assert!(!state_path(&paths, "airplay").exists());

        // A manifest update cannot revoke Stop: the unit is declared and the
        // exact installed unit file is present even with no service_specs.
        let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
        assert_eq!(outcome.active, Some(false));
        assert_eq!(audit_lines(&paths).len(), 2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn start_with_runtime_control_false_is_403_but_stop_is_allowed() {
        let root = unique("flag-false");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", false, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        assert_eq!(refusal_of(&error).map(Refusal::code), Some("runtime_control_denied"));

        let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
        assert!(!outcome.changed);
        assert_eq!(outcome.active, Some(false));
        assert_eq!(audit_lines(&paths).len(), 2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_spec_outside_services_denies_start_but_the_owned_unit_still_stops() {
        let root = unique("not-in-services");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, false, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        assert_eq!(refusal_of(&error).map(Refusal::code), Some("runtime_control_denied"));
        // Stop authority is the union: the exact unit file is enough even
        // though `services` omits the unit.
        let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
        assert_eq!(outcome.unit, "airplay-receiver.service");
        assert_eq!(outcome.active, Some(false));
        assert_eq!(audit_lines(&paths).len(), 2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn file_only_unit_can_stop_but_not_start() {
        for base in UNIT_BASES {
            let root = unique(&format!("file-only-{}", base.trim_matches('/').replace('/', "-")));
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            park(&paths);
            let unit = "airplay-receiver.service";
            receipt_with_files(
                &paths,
                "airplay",
                unit,
                true,
                false,
                false,
                &[(
                    format!("{base}/{unit}"),
                    "[Unit]\nDescription=airplay\n".into(),
                    "write",
                    true,
                )],
            )
            .save(&paths)
            .unwrap();
            fs::write(root.join("unit-state"), "active").unwrap();
            let script = fake_systemctl(&root, "normal");
            let engine = engine(&paths, &script);

            let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("runtime_control_denied"),
                "{base}: a file-only unit must not Start"
            );
            let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
            assert_eq!(outcome.unit, unit);
            assert!(outcome.changed);
            assert_eq!(outcome.active, Some(false));
            let calls = fs::read_to_string(root.join("calls.log")).unwrap();
            assert!(
                calls.contains(&format!("--no-block stop -- {unit}")),
                "{base}: {calls}"
            );
            assert!(!calls.contains("--no-block start"), "{base}: {calls}");
            assert_eq!(audit_lines(&paths).len(), 2);
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn adopted_receipts_have_no_service_surface() {
        let root = unique("adopted");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        // A forged adopted receipt: declared, granted and exactly owned, but
        // no manifest hash. Adoption must still get no /service surface.
        let mut installed = receipt(&paths, "wifi1b", "wifi1b-daemon.service", true, true, true);
        installed.manifest_sha256.clear();
        installed.save(&paths).unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("wifi1b"), &limits()).unwrap_err();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("runtime_control_denied"),
            "an adopted receipt must not Start"
        );
        let error = control_with(&paths, &engine, &stop("wifi1b"), &limits()).unwrap_err();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("unit_mismatch"),
            "an adopted receipt must not Stop"
        );
        let calls = root.join("calls.log");
        assert!(
            !calls.exists() || fs::read_to_string(&calls).unwrap().is_empty(),
            "systemctl ran for an adopted receipt"
        );
        assert_eq!(audit_lines(&paths).len(), 2, "the receipt hop is audited");
        assert!(!state_path(&paths, "wifi1b").exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn removal_units_include_declared_and_owned_but_not_adopted() {
        let root = unique("removal-units");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let unit = "airplay-receiver.service";
        let exact = format!("/etc/systemd/system/{unit}");
        let mut installed = receipt_with_files(
            &paths,
            "airplay",
            unit,
            true,
            true,
            false,
            &[(exact, "[Unit]\nDescription=airplay\n".into(), "write", true)],
        );
        installed.save(&paths).unwrap();
        assert_eq!(removal_units(&installed), vec![unit.to_string()]);

        // The exact file alone authorizes removal even when `services` omits
        // the unit.
        installed.services.clear();
        assert_eq!(removal_units(&installed), vec![unit.to_string()]);

        // A decoy file with no declaration is not a removal unit.
        installed.files[0].destination = format!("/app/share/{unit}");
        assert!(removal_units(&installed).is_empty());

        // A declared name is part of the removal set even without a matching
        // file, but an adopted receipt gets no package-unit surface.
        installed.files[0].destination = format!("/etc/systemd/system/{unit}");
        installed.services = vec![unit.to_string()];
        assert_eq!(removal_units(&installed), vec![unit.to_string()]);
        installed.manifest_sha256.clear();
        assert!(removal_units(&installed).is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_state_deletes_only_the_named_record() {
        let root = unique("remove-state");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        let dir = paths.service_state_dir();
        let demo = dir.join("demo.json");
        let other = dir.join("other.json");
        fs::write(&demo, b"{}").unwrap();
        fs::write(&other, b"{}").unwrap();

        remove_state(&paths, "demo").unwrap();
        assert!(!demo.exists());
        assert!(other.exists(), "an unrelated record was removed");
        remove_state(&paths, "demo").unwrap();
        assert!(other.exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn exact_base_remove_and_empty_hash_never_authorize_a_file_only_unit() {
        let unit = "airplay-receiver.service";
        for base in UNIT_BASES {
            for (label, operation, hash) in [
                ("remove-with-sha", "remove", Some("a".repeat(64))),
                ("write-without-sha", "write", None),
            ] {
                let root = unique(&format!("bad-record-{label}"));
                let paths = Paths::for_test(&root);
                paths.ensure_dirs().unwrap();
                park(&paths);
                let mut installed = receipt_with_files(
                    &paths,
                    "airplay",
                    unit,
                    true,
                    false,
                    false,
                    &[(
                        format!("{base}/{unit}"),
                        "[Unit]\nDescription=airplay\n".into(),
                        operation,
                        operation == "write",
                    )],
                );
                installed.files[0].sha256 = hash.unwrap_or_default();
                installed.save(&paths).unwrap();
                let script = fake_systemctl(&root, "normal");
                let engine = engine(&paths, &script);

                let error =
                    control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
                assert_eq!(
                    refusal_of(&error).map(Refusal::code),
                    Some("runtime_control_denied"),
                    "{base} {label}: a non-installed record must not Start"
                );
                let error =
                    control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap_err();
                assert_eq!(
                    refusal_of(&error).map(Refusal::code),
                    Some("unit_mismatch"),
                    "{base} {label}: a non-installed record must not Stop"
                );
                let calls = root.join("calls.log");
                assert!(
                    !calls.exists() || fs::read_to_string(&calls).unwrap().is_empty(),
                    "{base} {label}: systemctl ran for a non-installed record"
                );
                fs::remove_dir_all(&root).ok();
            }
        }
    }

    #[test]
    fn a_caller_unit_must_be_the_exact_granted_unit() {
        let root = unique("unit-mismatch");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let request = Request {
            id: "airplay".into(),
            action: Action::Start,
            unit: Some("airplay-helper.service".into()),
        };
        let error = control_with(&paths, &engine, &request, &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 403);
        assert_eq!(refusal.code(), "unit_mismatch");

        let unsafe_unit = Request {
            id: "airplay".into(),
            action: Action::Start,
            unit: Some("../airplay-receiver.service".into()),
        };
        let error = control_with(&paths, &engine, &unsafe_unit, &limits()).unwrap_err();
        assert_eq!(refusal_of(&error).map(Refusal::code), Some("bad_request"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn park_blocks_non_airplay_start_but_not_stop() {
        let root = unique("park");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&paths, "demo", "demo.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);
        unpark(&paths);

        let error = control_with(&paths, &engine, &start("demo"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 403);
        assert_eq!(refusal.code(), "park_required");
        assert!(audit_lines(&paths).is_empty(), "Park refuses before the receipt hop");

        // Stop is not Park-gated, even though the receipt has the grant.
        let outcome = control_with(&paths, &engine, &stop("demo"), &limits()).unwrap();
        assert_eq!(outcome.active, Some(false));
        assert_eq!(audit_lines(&paths).len(), 1);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn airplay_start_is_not_park_gated() {
        let root = unique("park-airplay");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);
        unpark(&paths);

        let started = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert!(started.changed);
        assert_eq!(started.active, Some(true));
        assert_eq!(audit_lines(&paths).len(), 1);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn start_and_stop_reach_the_target_and_repeat_idempotently() {
        let root = unique("roundtrip");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let started = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert!(started.changed);
        assert_eq!(started.active, Some(true));
        assert_eq!(started.enabled, Some(false));
        assert_eq!(started.unit, "airplay-receiver.service");

        let again = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert!(!again.changed);
        assert_eq!(again.active, Some(true));

        let stopped = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
        assert!(stopped.changed);
        assert_eq!(stopped.active, Some(false));

        let stopped_again = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
        assert!(!stopped_again.changed);
        assert_eq!(stopped_again.active, Some(false));

        assert_eq!(audit_lines(&paths).len(), 4, "one line per audited call");
        let calls = fs::read_to_string(root.join("calls.log")).unwrap();
        assert_eq!(calls.matches("--no-block start").count(), 1);
        assert_eq!(calls.matches("--no-block stop").count(), 1);
        assert!(
            !calls.lines().any(|line| line.starts_with("enable ")),
            "runtime control never enables: {calls}"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_deadline_that_arrives_first_is_a_timeout_not_a_failure() {
        let root = unique("timeout");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "stuck");
        let engine = engine(&paths, &script);

        let began = Instant::now();
        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let elapsed = began.elapsed();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 503);
        assert_eq!(refusal.code(), "service_start_timeout");
        assert!(refusal.message().contains("not confirmed"), "{refusal}");
        assert!(!refusal.message().contains("failed"), "{refusal}");
        assert!(elapsed < Duration::from_secs(2), "bounded: {elapsed:?}");

        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(state_path(&paths, "airplay")).unwrap()).unwrap();
        assert_eq!(record["ok"], false);
        assert_eq!(record["code"], "service_start_timeout");
        assert_eq!(record["active"], false, "the last observation is reported");
        assert_eq!(audit_lines(&paths).len(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&audit_lines(&paths)[0]).unwrap()
                ["result"],
            "timeout"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_hung_systemctl_is_killed_at_the_deadline() {
        let root = unique("hung");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "slow");
        let engine = engine(&paths, &script);

        let began = Instant::now();
        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let elapsed = began.elapsed();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("service_start_timeout")
        );
        assert!(elapsed < Duration::from_secs(2), "bounded: {elapsed:?}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_spawn_failure_is_systemd_unavailable() {
        let root = unique("no-systemd");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let mut engine = Engine::for_test(&paths);
        engine.no_systemd = false;
        engine.systemctl = root.join("missing-systemctl");

        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("systemd_unavailable")
        );
        let mut disabled = Engine::for_test(&paths);
        disabled.no_systemd = true;
        let error = control_with(&paths, &disabled, &start("airplay"), &limits()).unwrap_err();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("systemd_unavailable")
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_non_zero_queued_action_is_a_failure_with_the_specific_code() {
        let root = unique("fail");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "fail");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 503);
        assert_eq!(refusal.code(), "service_start_failed");
        let record: serde_json::Value =
            serde_json::from_slice(&fs::read(state_path(&paths, "airplay")).unwrap()).unwrap();
        assert_eq!(record["code"], "service_start_failed");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn only_exact_installed_unit_files_authorize() {
        let cases: [(&str, &str, &str, bool); 7] = [
            ("app", "/app/share/airplay-receiver.service", "write", true),
            (
                "wants",
                "/etc/systemd/system/multi-user.target.wants/airplay-receiver.service",
                "write",
                true,
            ),
            ("lib", "/lib/systemd/system/airplay-receiver.service", "write", false),
            (
                "nested",
                "/etc/systemd/system/nested/airplay-receiver.service",
                "write",
                true,
            ),
            (
                "remove",
                "/etc/systemd/system/airplay-receiver.service",
                "remove",
                false,
            ),
            (
                "retire",
                "/etc/systemd/system/airplay-receiver.service",
                "retire",
                false,
            ),
            (
                "restore",
                "/etc/systemd/system/airplay-receiver.service",
                "restore-replaced",
                false,
            ),
        ];
        for (label, destination, operation, write) in cases {
            let root = unique(&format!("decoy-{label}"));
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            park(&paths);
            receipt_with_files(
                &paths,
                "airplay",
                "airplay-receiver.service",
                true,
                true,
                true,
                &[(destination.to_string(), "[Unit]\n".into(), operation, write)],
            )
            .save(&paths)
            .unwrap();
            let script = fake_systemctl(&root, "normal");
            let engine = engine(&paths, &script);

            let error =
                control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("runtime_control_denied"),
                "{label}: a declared decoy must not authorize Start"
            );
            let error = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("unit_mismatch"),
                "{label}: a declared decoy must not authorize Stop"
            );

            // Without a `services` declaration the record is the only claim,
            // so a decoy must not authorize Stop either.
            receipt_with_files(
                &paths,
                "airplay",
                "airplay-receiver.service",
                true,
                false,
                false,
                &[(destination.to_string(), "[Unit]\n".into(), operation, write)],
            )
            .save(&paths)
            .unwrap();
            let error =
                control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("runtime_control_denied"),
                "{label}: a file-only decoy must not authorize Start"
            );
            let error = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("unit_mismatch"),
                "{label}: a file-only decoy must not authorize Stop"
            );
            let calls = root.join("calls.log");
            assert!(
                !calls.exists() || fs::read_to_string(&calls).unwrap().is_empty(),
                "{label}: systemctl ran for a non-owned unit"
            );
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn declared_app_decoy_cannot_stop() {
        let root = unique("declared-app-stop");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        // The S2 review's manifest-shaped case: the unit is declared and the
        // spec exists (runtime_control:false), but the only file is an `/app`
        // suffix decoy. Stop must not resolve it to the system unit.
        receipt_with_files(
            &paths,
            "airplay",
            "airplay-receiver.service",
            false,
            true,
            true,
            &[(
                "/app/share/airplay-receiver.service".into(),
                "[Unit]\nDescription=airplay\n".into(),
                "write",
                true,
            )],
        )
        .save(&paths)
        .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let error = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.status(), 403);
        assert_eq!(refusal.code(), "unit_mismatch");
        let calls = root.join("calls.log");
        assert!(
            !calls.exists() || fs::read_to_string(&calls).unwrap().is_empty(),
            "systemctl ran for a declared /app decoy"
        );
        assert_eq!(audit_lines(&paths).len(), 1, "the receipt hop is audited");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_usr_lib_unit_file_authorizes_start() {
        let root = unique("usr-lib");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt_with_files(
            &paths,
            "airplay",
            "airplay-receiver.service",
            true,
            true,
            true,
            &[(
                "/usr/lib/systemd/system/airplay-receiver.service".into(),
                "[Unit]\nDescription=airplay\n".into(),
                "write",
                true,
            )],
        )
        .save(&paths)
        .unwrap();
        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);

        let outcome = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert_eq!(outcome.active, Some(true));
        let calls = fs::read_to_string(root.join("calls.log")).unwrap();
        assert!(calls.contains("--no-block start"), "{calls}");
        assert!(
            !calls.lines().any(|line| line.starts_with("enable ")),
            "{calls}"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn retired_records_do_not_drift_but_writes_and_legacy_records_do() {
        let root = unique("retire-drift");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        let unit = "/etc/systemd/system/airplay-receiver.service";
        let unit_body = "[Unit]\nDescription=airplay\n";
        let legacy = "/app/share/scourge/packages/airplay/legacy.bin";
        let retired = "/app/share/scourge/packages/airplay/retired.bin";
        let removed = "/app/share/scourge/packages/airplay/removed.bin";
        let restored = "/app/share/scourge/packages/airplay/restored.bin";
        receipt_with_files(
            &paths,
            "airplay",
            "airplay-receiver.service",
            true,
            true,
            true,
            &[
                (unit.into(), unit_body.into(), "write", true),
                // A schema-1 record: no operation key means `""`, still an
                // installed, drift-checkable file.
                (legacy.into(), "legacy".into(), "", true),
                (retired.into(), "retired".into(), "write", true),
                (removed.into(), "removed".into(), "write", true),
                (restored.into(), "restored".into(), "write", true),
            ],
        )
        .save(&paths)
        .unwrap();

        // A later manifest update retires all three; the bytes are gone and
        // the records no longer describe installed files.
        for destination in [retired, removed, restored] {
            fs::remove_file(paths.host(destination).unwrap()).unwrap();
        }
        receipt_with_files(
            &paths,
            "airplay",
            "airplay-receiver.service",
            true,
            true,
            true,
            &[
                (unit.into(), unit_body.into(), "write", true),
                (legacy.into(), "legacy".into(), "", true),
                (retired.into(), String::new(), "retire", false),
                (removed.into(), String::new(), "remove", false),
                (restored.into(), String::new(), "restore-replaced", false),
            ],
        )
        .save(&paths)
        .unwrap();

        let script = fake_systemctl(&root, "normal");
        let engine = engine(&paths, &script);
        let outcome = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert_eq!(outcome.active, Some(true), "retired records must not drift");

        // A modified `write` record is drift.
        fs::write(paths.host(unit).unwrap(), "[Unit]\nDescription=drifted\n").unwrap();
        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.code(), "integrity_failed");
        assert!(
            refusal.message().contains(&format!("modified: {unit}")),
            "{refusal}"
        );

        // A legacy `""` record is still verified.
        fs::write(paths.host(unit).unwrap(), unit_body).unwrap();
        fs::write(paths.host(legacy).unwrap(), "tampered").unwrap();
        let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
        let refusal = refusal_of(&error).expect("typed refusal");
        assert_eq!(refusal.code(), "integrity_failed");
        assert!(
            refusal.message().contains(&format!("modified: {legacy}")),
            "{refusal}"
        );

        // Restoring both makes Start a no-op success again.
        fs::write(paths.host(legacy).unwrap(), "legacy").unwrap();
        let outcome = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap();
        assert!(!outcome.changed);
        assert_eq!(outcome.active, Some(true));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn stop_already_down_returns_without_queueing() {
        for (mode, state) in [("normal", "inactive"), ("unknown", "unknown"), ("empty", "")] {
            let root = unique(&format!("stop-down-{mode}"));
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            park(&paths);
            receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
                .save(&paths)
                .unwrap();
            fs::write(root.join("unit-state"), state).unwrap();
            let script = fake_systemctl(&root, mode);
            let engine = engine(&paths, &script);

            let began = Instant::now();
            let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
            assert!(!outcome.changed, "{mode}");
            assert!(began.elapsed() < Duration::from_secs(1), "{mode}");
            let calls = fs::read_to_string(root.join("calls.log")).unwrap();
            assert!(!calls.contains("--no-block stop"), "{mode}: {calls}");
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn stop_polling_accepts_vendor_unknown_and_empty() {
        for mode in ["stop-unknown", "stop-empty"] {
            let root = unique(&format!("stop-poll-{mode}"));
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            park(&paths);
            receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
                .save(&paths)
                .unwrap();
            fs::write(root.join("unit-state"), "active").unwrap();
            let script = fake_systemctl(&root, mode);
            let engine = engine(&paths, &script);

            let outcome = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap();
            assert!(outcome.changed, "{mode}");
            assert_eq!(outcome.active, Some(false), "{mode}");
            let calls = fs::read_to_string(root.join("calls.log")).unwrap();
            assert!(calls.contains("--no-block stop"), "{mode}: {calls}");
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn start_still_refuses_unknown_and_empty() {
        for mode in ["unknown", "empty"] {
            let root = unique(&format!("start-unknown-{mode}"));
            let paths = Paths::for_test(&root);
            paths.ensure_dirs().unwrap();
            park(&paths);
            receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
                .save(&paths)
                .unwrap();
            let script = fake_systemctl(&root, mode);
            let engine = engine(&paths, &script);

            let began = Instant::now();
            let error = control_with(&paths, &engine, &start("airplay"), &limits()).unwrap_err();
            assert_eq!(
                refusal_of(&error).map(Refusal::code),
                Some("service_start_timeout"),
                "{mode}"
            );
            assert!(began.elapsed() < Duration::from_secs(2), "{mode}");
            fs::remove_dir_all(&root).ok();
        }
    }

    #[test]
    fn a_hanging_active_probe_is_bounded() {
        let root = unique("hang-active-probe");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        park(&paths);
        receipt(&paths, "airplay", "airplay-receiver.service", true, true, true)
            .save(&paths)
            .unwrap();
        let script = fake_systemctl(&root, "hang-probe");
        let engine = engine(&paths, &script);

        let began = Instant::now();
        let error = control_with(&paths, &engine, &stop("airplay"), &limits()).unwrap_err();
        assert_eq!(
            refusal_of(&error).map(Refusal::code),
            Some("service_stop_timeout")
        );
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn refusal_bodies_have_exactly_the_contract_keys() {
        let body: serde_json::Value = serde_json::from_slice(
            &Refusal::UnitMismatch {
                id: "airplay".into(),
                unit: "other.service".into(),
            }
            .response()
            .body,
        )
        .unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["error"], "unit_mismatch");
        assert!(body["message"].as_str().is_some());
        assert_eq!(body.as_object().unwrap().len(), 3);
        assert_eq!(Refusal::StartTimeout { unit: "x.service".into() }.status(), 503);
    }
}
