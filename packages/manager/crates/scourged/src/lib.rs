// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! `scourged` / `scourge-pkg` command surface.

use anyhow::{bail, Context, Result};
use scourge_core::builtin;
use scourge_core::fetch::{self, FetchOptions};
use scourge_core::gates::Gates;
use scourge_core::guard::{self, MutationGuard};
use scourge_core::index::{Channel, Index, IndexEntry, SourceRef};
use scourge_core::http::{self, Request, Response};
use scourge_core::manager;
use scourge_core::migrate::{self, MigrationRequest};
use scourge_core::remove_migrated::{self, RemoveRequest};
use scourge_core::manifest::{sign_bundle, Bundle};
use scourge_core::service;
use scourge_core::source::{self, PinRequest, SourceLock, SourceProvenance};
use scourge_core::state::{new_job_id, Config, Installed, Job, Paths, Receipt, UiSeen};
use scourge_core::transaction::{
    build_plan_with, is_stale_plan, sigfree_plan, stale_plan, Engine,
};
use scourge_core::upgrade;
use scourge_core::util;
use scourge_core::vehicle;
use scourge_core::warnings::{self, validate_accepted, Consent};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const USAGE: &str = "\
SCOURGE package manager

usage:
  scourge-pkg plan <bundle-dir> [--json] [--allow-unsigned] [--gates FILE]
      [--source ID [--channel stable|dev]]
  scourge-pkg apply <bundle-dir> --approve [--accept-warning CODE|ID]...
      [--consent-fp FP] [--confirm-h1] [--allow-unsigned]
      [--source ID [--channel stable|dev]]
  scourge-pkg apply-detached <bundle-dir> --approve [--accept-warning CODE|ID]...
      [--consent-fp FP] [--confirm-h1] [--allow-unsigned]
  scourge-pkg job <id> | jobs
  scourge-pkg apply-builtin sigfree --approve [--gates FILE]
  scourge-pkg list [--json]
  scourge-pkg status <package> [--json]
  scourge-pkg verify <package> [--json]
  scourge-pkg netpolicy [--render] [--apply] [--json]
      exit 0 = applied + clean, 2 = audit-only, 3 = violation/apply failed
  scourge-pkg remove <package> [--approve] [--json] [--allow-unsigned]
      [--consent-fp FP] [--accept-warning CODE|ID]... [--confirm-h1]
  scourge-pkg transfer <host> <id> --to <package> --generation N --approve
  scourge-pkg registry [--host tweaks|network] [--json]
  scourge-pkg adopt <legacy-id> [--approve] [--json]
  scourge-pkg migrate --legacy <id> --bundle <dir> --catalog <json>
      --catalog-sha256 <64-hex> [--allow-unsigned]
      [--restore-source <path>] [--restore-sha256 <hash>]
      [--accept-warning CODE|ID]... [--confirm-h1] [--approve] [--json]
  scourge-pkg layout [--rebuild] [--json]
  scourge-pkg source add <index.json|entry.json|inline-json> [--index FILE] [--replace] [--json]
  scourge-pkg source list [--json]
  scourge-pkg source check <id> [--channel stable|dev] [--offline] [--media DIR]
      [--json] [--depth N] [--timeout SECS]
      [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
  scourge-pkg source switch <id> --ref tag:NAME|branch:NAME|commit:SHA|asset:RELEASE
      [--channel stable|dev] [--expected-pin PIN|none] [--approve] [--allow-unsigned]
      [--offline] [--media DIR] [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
  scourge-pkg source reset <id> [--channel stable|dev] [--approve] [--allow-unsigned]
      [--offline] [--media DIR] [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
  scourge-pkg audit [--json] [--limit N]
  scourge-pkg support bundle [--out FILE]
  scourge-pkg recover [--json]
  scourge-pkg self status [--json]
  scourge-pkg self install <generation-dir> --approve [--json]
  scourge-pkg self apply <generation-dir> --approve [--json]
  scourge-pkg self rollback --approve [--json]
  scourge-pkg self revert --approve [--reason TEXT] [--json]
  scourge-pkg self healthcheck [--budget SECS] [--interval-ms MS] [--if-pending] [--json]
  scourge-launch --ready [--resolve <role>]
  scourge-pkg config [--json] [--set-package-mode permissioned|root --approve [--confirm-root]]
  scourge-pkg probe-smack [--json]
  scourge-pkg sign <bundle-dir> --key-id ID --seed-hex HEX
  scourge-pkg keygen
  scourged [serve] [--bind 127.0.0.1:8094]

apply requires every Hard warning separately (--accept-warning) and the
current plan consent fingerprint. There is no wildcard or accept-all. A
warning with a stable code is accepted by that code (bundle.unsigned,
catalog.unsigned, remove.unsigned-bundle); the code resolves to exactly one
H1 warning and the receipt records both the code and its warn-<hex> ID.
Warnings without a code are accepted by ID. --confirm-h1 is a boolean flag:
a value after it is a usage error. An H1 needs its code or ID *and*
--confirm-h1 under the current plan.

source pins are discovery state, not installs: `sources.lock` records the
resolved commit, the manifest digest and (for a release asset) the artifact
digest. `check` reports first-pin, no-change, same-version-new-commit,
version-advanced, tag-moved, branch-rewritten, manifest-rewritten or
asset-reuploaded, and exits 10 when an update is available. `switch`/`reset`
write the pin only after the fetch resolves and every digest verifies, and
only when the lock still holds `--expected-pin` (compare-and-swap; the default
is the pin as it stood when the command started). A moved tag or a rewritten
branch needs --approve. A first pin from a repository the lock has never
recorded is the repo-trust H1: --allow-unsigned is that consent, never a
signature check, and no trust store is involved.

--offline uses local paths and cached copies only, and never falls back to the
network. A local path is read in place and no repository content is executed:
fetches stage a bare repository under the temporary directory.

A release asset is read from --media or the cache, or fetched over https://
with curl (never from http, ftp, file or an opaque scheme), verified against
the index sha256 and only then staged. --asset-origin adds one allowed
https://host[:port] asset origin; --asset-redirects allows that many manually
validated redirect hops (default 0, and a hop to any other origin is refused
before its body is read).

--allow-unsigned is the owner's explicit consent to apply a bundle with no
verified signature, which then carries the unsigned H1. It is not a signing
requirement and needs no trust store: a missing trust directory is normal.

`migrate` replaces one catalogued legacy install with a managed package in one
journaled plan: the catalog digest must match --catalog-sha256, exactly one
complete captured set must match, the legacy unit is stopped and verified
quiesced, the patched host QML is restored from the mapped host_variants[]
entry, the exact legacy files are retired and the `battery` receipt records the
migration. It is not apply: a managed receipt for the package, a live package
under the catalog's legacy id, a recorded migration, a reserved manager unit, a
pending transaction or an existing marker all stop it; an existing A1 adoption
of the legacy install is reused, never refused. Without --approve it is a dry
run that prints the warnings, consent fingerprint, set id, catalog hash and
resolved variant; with it, `--consent-fp` must repeat that fingerprint (a
missing or stale one is `stale plan`, exactly like the HTTP surface) and
`--json` prints the receipt alone.

`remove` of a package installed by `migrate` is the ordered inverse, not generic
removal: the new unit is stopped and disabled and verified quiescent, the package
files are removed (owner data and the shared unit file stay), the previous unit
is written back from the migration snapshot, `daemon-reload` runs, the patched
host QML and the legacy QML/daemon/helpers are restored, and only then is the
legacy unit enabled and started as the migration captured it. The legacy receipt
is restored, the marker is removed and the registry and layout are published in
the same commit. It needs the same consent as `migrate` (`--approve`,
`--consent-fp` repeating the dry run's fingerprint — required, never defaulted
— every `remove.*` hard code and `--confirm-h1`), plus `--allow-unsigned` when
the receipt's trust decision is `unsigned`. Without
`--approve` it is a dry run that prints the dry-run document with `--json`: the
migration id, the snapshot hash, the warnings and the consent fingerprint. A
generic removal keeps its `--approve`-only path.

`self` keeps the manager in one selected generation. `status` reports the
selector, the current generation and the factory baseline. `install` verifies a
hash-pinned candidate tree (bin/, systemd/, share/, manager.json) and publishes
it as state/versions/<version>+<build>, then points the one `current` symlink
at it. `rollback` returns that symlink to the previous verified generation.
Release 1 keeps the unit set image-fixed: a candidate that adds, drops or
renames a unit is refused, and no switch rewrites a unit file. Signatures are
recorded as none; pins are integrity evidence, never an authenticity claim.

`self apply` is the restarting switch: under the mutation lock it writes
state/upgrade.fence and state/manager/journal.json (fence, drained,
rename-intent, renamed), drains the job queue, renames `current`, and releases
the lock before any service is restarted. The fence stays held until
`self healthcheck` counts a ready 200 for the handoff; while it is held every
package, source, job and layout mutator exits 18 and `recover`, `self status`,
`self rollback` and `self healthcheck` still work. Three boots that never
report healthy revert that generation to the factory tree and leave
state/manager/degraded.json naming the reason; other generations' counters are
untouched. `recover` replays the journal: a fence before the rename keeps the
previous generation, a rename without health counts the candidate, and a
rename with a matching healthy record commits.

`audit` reads the operation trail (`state/audit/events.jsonl`) and never
writes it: a line that is not a well-formed event is counted and skipped, not
fatal. Each mutation records an `intent` before its first effect and an
`outcome` after its commit record, joined by the transaction id. An intent with
no outcome reads as `interrupted`. A failed *outcome* append never undoes a
commit: `state/audit.status` becomes `degraded` and the receipt carries
`audit: degraded`.

`support bundle` writes one tar.gz built from an allowlist of fields (health,
self status, package list, audit, last receipt, recovery state, netpolicy,
manifest digests and `ss`), capped at 8 MiB. Owner data, credentials, Wi-Fi and
SSH keys, environment dumps and full logs are not on the list and have no path
into a bundle; a name outside it is refused with the reason.

`self healthcheck --budget SECS` is the boot probe: it polls readiness until it
commits or reverts, or until the clock runs out, and `--if-pending` makes an
idle boot green (nothing was awaiting health). The shipped
scourge-manager-healthcheck.service runs the factory binary with the 120 s
budget; on a failed probe it starts scourge-manager-rollback.service, which runs
`self revert --approve` from the factory tree and records why in
state/manager/degraded.json. A revert is not a lockout: the next verified
handoff clears the record, and `self rollback` still returns to the previous
generation.

Every mutating command is refused while a transaction is pending or a
recovery has not verified. There is no override flag:

  exit 2   degraded             a handoff is not healthy yet (self healthcheck)
  exit 3   blocked              a queued job must be drained before a switch
  exit 17  transaction-pending  a transaction did not finish; run `scourge-pkg recover`
  exit 18  refused              a recovery attempt did not verify (read
                                 state/recovery.marker), a manager handoff is
                                 fenced, or a `self` request was refused; the
                                 message names which
  exit 64  usage                malformed `self` command line

environment:
  SCOURGE_ROOT       state root (default /rw_data/scourge)
  SCOURGE_FS_ROOT    host root used for destinations (default /)
  SCOURGE_GATES      gate table path (default embedded config/update_gates.json)
  SCOURGE_NO_SYSTEMD set to skip service activation and the AppHomeScreen
                     restart (tests only)
  SCOURGE_DBUS_SEND  dbus-send used by home-ui-refresh (default: PATH)
  SCOURGE_HOMEUI_PROC /proc root used by home-ui-refresh discovery
";

#[derive(Debug, Clone)]
struct Args {
    command: String,
    positional: Vec<String>,
    flags: HashMap<String, String>,
    repeated: HashMap<String, Vec<String>>,
    /// Flags whose value came from the command line (`--flag value` or
    /// `--flag=value`), as opposed to the implicit `true` a bare flag gets.
    /// A boolean-only flag uses this to refuse `--flag true` instead of
    /// silently reading the token as its value.
    valued: HashSet<String>,
}

impl Args {
    fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(|s| s.as_str())
    }
    fn values(&self, name: &str) -> Vec<String> {
        self.repeated.get(name).cloned().unwrap_or_default()
    }
    fn bool(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }
    /// True when the caller wrote an explicit value for this flag rather than
    /// using it bare.
    fn valued(&self, name: &str) -> bool {
        self.valued.contains(name)
    }
}

fn parse_args(argv: Vec<String>) -> Result<Args> {
    if argv.is_empty() {
        return Ok(Args {
            command: "help".into(),
            positional: Vec::new(),
            flags: HashMap::new(),
            repeated: HashMap::new(),
            valued: HashSet::new(),
        });
    }
    let mut command = argv[0].clone();
    if command.starts_with('-') {
        command = "help".into();
    }
    let mut positional = Vec::new();
    let mut flags = HashMap::new();
    let mut repeated: HashMap<String, Vec<String>> = HashMap::new();
    let mut valued = HashSet::new();
    let mut i = if command == "help" { 0 } else { 1 };
    while i < argv.len() {
        let arg = &argv[i];
        if let Some(rest) = arg.strip_prefix("--") {
            let (key, value) = if let Some((k, v)) = rest.split_once('=') {
                valued.insert(k.to_string());
                (k.to_string(), v.to_string())
            } else if i + 1 < argv.len() && !argv[i + 1].starts_with('-') {
                i += 1;
                valued.insert(rest.to_string());
                (rest.to_string(), argv[i].clone())
            } else {
                (rest.to_string(), "true".into())
            };
            flags.insert(key.clone(), value.clone());
            repeated.entry(key).or_default().push(value);
        } else {
            positional.push(arg.clone());
        }
        i += 1;
    }
    Ok(Args {
        command,
        positional,
        flags,
        repeated,
        valued,
    })
}

fn paths_from_env() -> Paths {
    let root = std::env::var_os("SCOURGE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/rw_data/scourge"));
    let fs_root = std::env::var_os("SCOURGE_FS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    Paths { root, fs_root }
}

fn gates_from_args(args: &Args) -> Result<Gates> {
    Gates::load(args.flag("gates").map(Path::new))
}

/// Verify the signature and return the consent-visible trust decision.
fn trust_decision(bundle: &Bundle, trust_dir: &Path, allow_unsigned: bool) -> Result<String> {
    let key_id = bundle.verify_signature(trust_dir, allow_unsigned)?;
    Ok(if key_id == "unsigned" {
        "unsigned".to_string()
    } else {
        format!("signed:{key_id}")
    })
}

/// The source pin a source-managed install is consented under.
///
/// `--source <id>` names the package whose pin in `sources.lock` these bytes
/// came from; the pin must already describe this bundle's manifest (or, for a
/// release asset, its artifact digest), so provenance is never inferred from
/// the bundle itself. No flag means a plain local/USB bundle with no source
/// provenance.
fn install_source(
    paths: &Paths,
    args: &Args,
    bundle: &Bundle,
) -> Result<Option<SourceProvenance>> {
    let id = match args.flag("source") {
        Some(id) => id.to_string(),
        None => return Ok(None),
    };
    if id != bundle.manifest.id {
        bail!(
            "--source {id} does not name this bundle: its manifest id is {}",
            bundle.manifest.id
        );
    }
    let channel = Channel::parse(args.flag("channel").unwrap_or("stable"))?;
    Ok(Some(source::provenance_for_bundle(
        &paths.sources_lock_path(),
        &id,
        channel,
        &bundle.manifest_sha256,
        // The digest of the bundle's own verified bytes; an asset pin is
        // compared against it, never against a value the caller supplied.
        Some(&bundle.artifact_sha256),
    )?))
}

/// `--confirm-h1` is a bare boolean, never a phrase: `--confirm-h1 <value>`
/// and `--confirm-h1=<value>` are both usage errors. The parser records
/// whether the caller supplied a value, so a bare flag and an explicit
/// `--confirm-h1 true` cannot be confused.
fn confirm_h1_flag(args: &Args) -> Result<bool> {
    match args.flag("confirm-h1") {
        None => Ok(false),
        Some(value) if args.valued("confirm-h1") => Err(manager::usage(format!(
            "--confirm-h1 takes no value (got {value:?}); it is the boolean typed confirmation"
        ))),
        Some(_) => Ok(true),
    }
}

/// Resolve `--accept-warning` values (stable codes or uncoded warning IDs)
/// against the current plan and fill both the paired record and the
/// compatibility ID list from that one resolution.
///
/// `require_fingerprint` binds the consent to the dry run the owner read: a
/// surface that promises `409 stale_plan` must not fall back to a freshly
/// rebuilt plan's fingerprint behind the caller's back, because a registry or
/// catalog change between the two would then be accepted silently. `migrate`
/// and the migrated-removal inverse require it; the `apply` flags keep their
/// historical default so existing invocations do not change meaning.
fn consent_from_args(
    args: &Args,
    plan: &scourge_core::transaction::Plan,
    require_fingerprint: bool,
) -> Result<Consent> {
    let mut consent = warnings::consent_for(
        &plan.warnings,
        &args.values("accept-warning"),
        confirm_h1_flag(args)?,
    )?;
    consent.plan_id = plan.plan_id.clone();
    consent.consent_fp = match args.flag("consent-fp") {
        Some(value) => value.to_string(),
        None if require_fingerprint => {
            return Err(stale_plan(format!(
                "--consent-fp is required: pass the consent fingerprint the dry run printed \
                 (current plan {})",
                plan.consent_fp
            )))
        }
        None => plan.consent_fp.clone(),
    };
    Ok(consent)
}


/// The HTTP form of the CLI consent: `accept_warnings` carries stable codes,
/// `accepted_warning_ids` remains the compatibility list (an old client sends
/// IDs only). Both are resolved against the same plan and must agree.
fn request_consent(
    warnings: &[scourge_core::warnings::PlanWarning],
    accept_warnings: &[String],
    accepted_warning_ids: &[String],
    confirm_h1: bool,
) -> Result<Consent> {
    let mut values = accept_warnings.to_vec();
    for id in accepted_warning_ids {
        let warning = warnings
            .iter()
            .find(|warning| &warning.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown warning ID: {id}"))?;
        if warning.severity != scourge_core::warnings::WarningSeverity::Hard {
            bail!("warning {id} is soft and has no accept control");
        }
        if warning.code.is_empty() {
            // A legacy client's ID for an uncoded warning is still the
            // acceptance; a coded warning must arrive as its code.
            values.push(id.clone());
        } else if !accept_warnings.iter().any(|code| *code == warning.code) {
            bail!(
                "warning {id} has the stable code {}; accept the code, not the ID",
                warning.code
            );
        }
    }
    warnings::consent_for(warnings, &values, confirm_h1)
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// A numeric flag, refused as a usage error when it is not a plain integer.
/// Silently ignoring a malformed `--budget` would let a unit claim a clock it
/// never used, so it is a stop (exit 64), never a default.
fn number_flag(args: &Args, name: &str) -> Result<Option<u64>> {
    match args.flag(name) {
        None => Ok(None),
        Some(text) => text
            .trim()
            .parse::<u64>()
            .map(Some)
            .map_err(|_| manager::usage(format!("--{name} must be a whole number of units"))),
    }
}

fn require_bundle(args: &Args) -> Result<&str> {
    args.positional
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing bundle directory"))
}

pub fn run(argv: Vec<String>) -> Result<i32> {
    let args = parse_args(argv)?;
    if matches!(args.command.as_str(), "help" | "-h") {
        print!("{USAGE}");
        return Ok(0);
    }
    let paths = paths_from_env();
    paths.ensure_dirs().ok();
    let engine = Engine::new(&paths);

    match args.command.as_str() {
        "plan" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            let default_trust = paths.trust();
            let trust_dir = args.flag("trust").map(Path::new).unwrap_or(&default_trust);
            let trust = trust_decision(&bundle, trust_dir, args.bool("allow-unsigned"))?;
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let provenance = install_source(&paths, &args, &bundle)?;
            let plan = build_plan_with(
                &bundle,
                &gates,
                &paths,
                installed.as_ref(),
                &trust,
                provenance.as_ref(),
            )?;
            if args.bool("json") {
                print_json(&plan.view())?;
            } else {
                print!("{}", plan.summary());
            }
            Ok(0)
        }
        "apply" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            let default_trust = paths.trust();
            let trust_dir = args.flag("trust").map(Path::new).unwrap_or(&default_trust);
            let trust = trust_decision(&bundle, trust_dir, args.bool("allow-unsigned"))?;
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let provenance = install_source(&paths, &args, &bundle)?;
            let plan = build_plan_with(
                &bundle,
                &gates,
                &paths,
                installed.as_ref(),
                &trust,
                provenance.as_ref(),
            )?;
            if !args.bool("approve") {
                print!("{}", plan.summary());
                bail!("refusing to apply without --approve");
            }
            let consent = consent_from_args(&args, &plan, false)?;
            plan.validate_consent(&consent, &paths)
                .map_err(|e| anyhow::anyhow!("{e:#}; re-run plan and pass --accept-warning for every hard warning"))?;
            let receipt = engine.apply_consented(&plan, &consent)?;
            netpolicy_refresh(&paths);
            if args.bool("json") {
                print_json(&receipt)?;
            } else {
                println!(
                    "status={} package={} version={} transaction={}",
                    receipt.status, receipt.package, receipt.version, receipt.transaction
                );
                if receipt.requires_reboot {
                    println!("reboot_required=1");
                }
            }
            Ok(0)
        }
        "apply-builtin" => {
            let id = require_bundle(&args)?;
            if id != "sigfree" {
                bail!("the only built-in package is sigfree");
            }
            let gates = gates_from_args(&args)?;
            let plan = sigfree_plan(&gates, &paths)?;
            if !args.bool("approve") {
                print!("{}", plan.summary());
                bail!("refusing to apply without --approve");
            }
            let consent = Consent {
                plan_id: plan.plan_id.clone(),
                consent_fp: plan.consent_fp.clone(),
                accepted_warnings: Vec::new(),
                accepted_warning_ids: Vec::new(),
                confirm_h1: false,
            };
            let receipt = engine.apply_consented(&plan, &consent)?;
            netpolicy_refresh(&paths);
            print_json(&receipt)?;
            Ok(0)
        }
        "apply-detached" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            let default_trust = paths.trust();
            let trust_dir = args.flag("trust").map(Path::new).unwrap_or(&default_trust);
            let trust = trust_decision(&bundle, trust_dir, args.bool("allow-unsigned"))?;
            if !args.bool("approve") {
                bail!("refusing to queue without --approve");
            }
            // Queueing a job is a mutation: the guard comes first and is held
            // through the job save, so a pending transaction or an unfinished
            // recovery refuses the queue with 17/18 like every other mutator.
            let _guard = MutationGuard::acquire(&paths, "job-accept")?;
            vehicle::check_park(&paths).map_err(anyhow::Error::new)?;
            if Job::active(&paths)?.is_some() {
                bail!("another mutating job is already active");
            }
            // Validate the plan before accepting the job; a queued job must
            // not be a surprise failure caused by an obviously bad bundle.
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let plan = build_plan_with(&bundle, &gates, &paths, installed.as_ref(), &trust, None)?;
            if plan.mutations.is_empty() && !plan.protected {
                bail!("nothing to do for {}", plan.id);
            }
            let consent = consent_from_args(&args, &plan, false)?;
            plan.validate_consent(&consent, &paths).map_err(|e| {
                anyhow::anyhow!("{e:#}; re-run plan and pass --accept-warning for every hard warning")
            })?;
            let id = new_job_id();
            // Copy the complete bundle into local state before accepting the
            // job. The USB stick or SSH upload can disappear afterwards.
            let need = dir_size(&bundle.root)? + 8 * 1024 * 1024;
            let (free, _) = util::free_space(&paths.jobs())?;
            if free < need {
                bail!(
                    "not enough local space to stage {}: need {} bytes, {} free",
                    bundle.manifest.id,
                    need,
                    free
                );
            }
            let staged = paths.jobs().join(&id).join("bundle");
            stage_bundle(&bundle.root, &staged)?;
            let job = Job::new(
                id.clone(),
                staged.to_string_lossy().to_string(),
                args.bool("allow-unsigned"),
                &plan.plan_id,
                &plan.plan_sha256,
                &plan.consent_fp,
                &consent.accepted_warnings,
                &consent.accepted_warning_ids,
                consent.confirm_h1,
                &trust,
            );
            job.save(&paths)?;
            println!("{id}");
            Ok(0)
        }
        "job" => {
            let id = require_bundle(&args)?;
            let job = Job::load(&paths, id)?
                .ok_or_else(|| anyhow::anyhow!("no such job: {id}"))?;
            print_json(&job)?;
            Ok(0)
        }
        "jobs" => {
            let jobs = Job::list(&paths)?;
            if args.bool("json") {
                print_json(&jobs)?;
            } else {
                for job in jobs {
                    println!(
                        "{:<24} {:<10} {}",
                        job.id, job.status, job.bundle
                    );
                }
            }
            Ok(0)
        }
        "remove" => {
            let id = require_bundle(&args)?;
            // One dispatch, two contracts. A migrated receipt goes through the
            // ordered inverse and its consent document; an ordinary removal
            // keeps the existing --approve-only path (docs/25 §4.2).
            let installed = Installed::load(&paths, id)?;
            let migrated = installed
                .as_ref()
                .is_some_and(|receipt| receipt.migration.is_some());
            if !migrated {
                if !args.bool("approve") {
                    bail!("refusing to remove {id} without --approve");
                }
                let receipt = engine.remove(id)?;
                netpolicy_refresh(&paths);
                print_json(&receipt)?;
                return Ok(0);
            }
            let request = RemoveRequest {
                package: id.to_string(),
                allow_unsigned: args.bool("allow-unsigned"),
                approve: args.bool("approve"),
            };
            let gates = gates_from_args(&args)?;
            let plan = remove_migrated::plan(&paths, &gates, &request)?;
            if !request.approve {
                // The dry run is the consent document. An approved run prints
                // the receipt, so `--json` is always exactly one document.
                if args.bool("json") {
                    print_json(&remove_migrated::view(&plan)?)?;
                } else {
                    print!("{}", plan.summary());
                }
                eprintln!(
                    "dry run: pass --approve and accept every hard warning to undo the migration"
                );
                return Ok(0);
            }
            let consent = consent_from_args(&args, &plan, true)?;
            plan.validate_consent(&consent, &paths).map_err(|e| {
                anyhow::anyhow!(
                    "{e:#}; re-run remove and pass --accept-warning for every hard warning"
                )
            })?;
            let receipt = remove_migrated::apply(&paths, &gates, &request, &consent)?;
            netpolicy_refresh(&paths);
            print_json(&receipt)?;
            Ok(0)
        }
        "transfer" => {
            let host = args
                .positional
                .first()
                .map(|s| s.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing contribution host"))?;
            let id = args
                .positional
                .get(1)
                .map(|s| s.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing contribution id"))?;
            let to = args
                .flag("to")
                .ok_or_else(|| anyhow::anyhow!("--to <package> is required"))?;
            let generation = args
                .flag("generation")
                .ok_or_else(|| anyhow::anyhow!("--generation <registry generation> is required"))
                .and_then(|value| {
                    value
                        .parse::<u64>()
                        .map_err(|_| anyhow::anyhow!("--generation must be an integer"))
                })?;
            if !args.bool("approve") {
                bail!("refusing to transfer {host} {id} to {to} without --approve");
            }
            let receipt = engine.transfer(host, id, to, generation)?;
            print_json(&receipt)?;
            Ok(0)
        }
        "registry" => {
            let filter = args.flag("host");
            if let Some(host) = filter {
                if !scourge_core::registry::HOSTS.iter().any(|(name, _)| *name == host) {
                    bail!("host must be `tweaks` or `network`");
                }
            }
            let generation = paths.registry_rev()?;
            let entries = scourge_core::registry::live_entries(&paths)?;
            let tombstones = scourge_core::registry::tombstones(&paths)?;
            let mut hosts = Vec::new();
            for (host, abi) in scourge_core::registry::HOSTS {
                if filter.is_some_and(|only| only != *host) {
                    continue;
                }
                let live: Vec<serde_json::Value> = entries
                    .iter()
                    .filter(|entry| entry.host == *host)
                    .map(|entry| {
                        json!({
                            "id": entry.id,
                            "owner": entry.owner,
                        })
                    })
                    .collect();
                let retired: Vec<&scourge_core::registry::Tombstone> = tombstones
                    .iter()
                    .filter(|tombstone| tombstone.host == *host)
                    .collect();
                hosts.push(json!({
                    "host": host,
                    "host_abi": abi,
                    "entries": live,
                    "tombstones": retired,
                }));
            }
            let value = json!({"generation": generation, "hosts": hosts});
            if args.bool("json") {
                print_json(&value)?;
            } else {
                println!("generation={generation}");
                for host in value["hosts"].as_array().into_iter().flatten() {
                    println!("{} ({})", host["host"].as_str().unwrap_or("?"), host["host_abi"].as_str().unwrap_or("?"));
                    for entry in host["entries"].as_array().into_iter().flatten() {
                        println!(
                            "  {:<32} owner={} generation={}",
                            entry["id"].as_str().unwrap_or("?"),
                            entry["owner"]["package"].as_str().unwrap_or("?"),
                            entry["owner"]["generation"].as_u64().unwrap_or(0)
                        );
                    }
                    for tombstone in host["tombstones"].as_array().into_iter().flatten() {
                        println!(
                            "  {:<32} tombstone {} from {} (generation {})",
                            tombstone["id"].as_str().unwrap_or("?"),
                            tombstone["reason"].as_str().unwrap_or("?"),
                            tombstone["prior_package"].as_str().unwrap_or("?"),
                            tombstone["prior_generation"].as_u64().unwrap_or(0)
                        );
                    }
                }
            }
            Ok(0)
        }
        "adopt" => {
            let legacy_id = require_bundle(&args)?;
            let approve = args.bool("approve");
            if !approve {
                eprintln!("dry run: pass --approve to snapshot and write the adopted receipt");
            }
            let result = scourge_core::adopt::adopt(&paths, legacy_id, approve)?;
            if args.bool("json") || approve {
                print_json(&result)?;
            } else {
                println!(
                    "{} {} -> package {} ({} managed, {} owner data){}",
                    result.status,
                    result.legacy_id,
                    result.package,
                    result.managed.len(),
                    result.owner_data.len(),
                    if result.service_active {
                        " [service active: stop required]"
                    } else {
                        ""
                    }
                );
            }
            Ok(0)
        }
        "migrate" => {
            let required = |name: &str| -> Result<String> {
                args.flag(name)
                    .map(|value| value.to_string())
                    .ok_or_else(|| manager::usage(format!("--{name} is required for migrate")))
            };
            let request = MigrationRequest {
                legacy_id: required("legacy")?,
                bundle: required("bundle")?,
                catalog: required("catalog")?,
                catalog_sha256: required("catalog-sha256")?,
                allow_unsigned: args.bool("allow-unsigned"),
                restore_source: args.flag("restore-source").map(|value| value.to_string()),
                restore_sha256: args.flag("restore-sha256").map(|value| value.to_string()),
                approve: args.bool("approve"),
            };
            let gates = gates_from_args(&args)?;
            let plan = migrate::plan(&paths, &gates, &request)?;
            if !request.approve {
                // The dry run is the consent document. An approved run prints
                // the receipt and nothing else, so `--json` is always exactly
                // one document: the same shape `apply --json` and
                // `POST /migrate` return.
                if args.bool("json") {
                    print_json(&migrate::view(&plan)?)?;
                } else {
                    print!("{}", plan.summary());
                }
                eprintln!(
                    "dry run: pass --approve and accept every hard warning to migrate"
                );
                return Ok(0);
            }
            let consent = consent_from_args(&args, &plan, true)?;
            plan.validate_consent(&consent, &paths).map_err(|e| {
                anyhow::anyhow!(
                    "{e:#}; re-run migrate and pass --accept-warning for every hard warning"
                )
            })?;
            let receipt = migrate::apply(&paths, &gates, &request, &consent)?;
            netpolicy_refresh(&paths);
            if args.bool("json") {
                print_json(&receipt)?;
            } else {
                println!(
                    "status={} package={} version={} transaction={}",
                    receipt.status, receipt.package, receipt.version, receipt.transaction
                );
            }
            Ok(0)
        }
        "layout" => {
            let revision = if args.bool("rebuild") {
                let _guard = MutationGuard::acquire(&paths, "layout-rebuild")?;
                let revision = paths.bump_registry_rev()?;
                scourge_core::registry::publish(&paths, revision)?;
                scourge_core::layout::publish(&paths, revision)?;
                revision
            } else {
                paths.registry_rev()?
            };
            let document = scourge_core::layout::document(&paths, revision)?;
            if args.bool("json") {
                print_json(&document)?;
            } else {
                for tile in &document.tiles {
                    println!(
                        "{:<20} page {} cell {:>2} (order {})",
                        tile.tile_id, tile.page, tile.cell, tile.order
                    );
                }
                for entry in &document.all_apps {
                    println!(
                        "{:<20} All Apps ({})",
                        entry["tile_id"].as_str().unwrap_or("?"),
                        entry["reason"].as_str().unwrap_or("overflow")
                    );
                }
            }
            Ok(0)
        }
        "list" => {
            let list = engine.list()?;
            if args.bool("json") {
                print_json(&list)?;
            } else {
                for e in list {
                    println!(
                        "{:<20} {:<10} {:<14} {:<12} {}{}",
                        e.id,
                        e.version,
                        e.status,
                        e.provenance,
                        if e.protected { "protected " } else { "" },
                        e.display_name
                    );
                }
            }
            Ok(0)
        }
        "status" => {
            let id = require_bundle(&args)?;
            let gates = gates_from_args(&args)?;
            let installed = Installed::load(&paths, id)?;
            let verify = engine.verify(id, &gates)?;
            let value = json!({
                "id": id,
                "installed": installed,
                "verify": verify,
                "config": Config::load(&paths)?,
            });
            if args.bool("json") {
                print_json(&value)?;
            } else {
                println!("{id}");
                for item in &verify {
                    println!("  {:<40} {:<10} {}", item.name, item.status, item.detail);
                }
            }
            Ok(0)
        }
        "verify" => {
            let id = require_bundle(&args)?;
            let gates = gates_from_args(&args)?;
            let items = engine.verify(id, &gates)?;
            if args.bool("json") {
                print_json(&items)?;
            } else {
                for item in &items {
                    println!("{:<40} {:<10} {}", item.name, item.status, item.detail);
                }
            }
            if items.iter().any(|i| {
                !matches!(i.status.as_str(), "ok" | "ok-anchors" | "image-baked" | "unprovisioned")
            }) {
                return Ok(3);
            }
            Ok(0)
        }
        "netpolicy" => {
            if args.bool("render") {
                print!("{}", scourge_core::netpolicy::render_ruleset());
                return Ok(0);
            }
            let report = if args.bool("apply") {
                scourge_core::netpolicy::refresh(&paths)?
            } else {
                scourge_core::netpolicy::refresh_with(&paths, Path::new("/proc"), false)?
            };
            if args.bool("json") {
                // The same document `GET /netpolicy` serves: the stored report
                // plus the approved inventory, with `ok` derived rather than
                // stored (a clean audit is not a pass unless the ruleset was
                // applied by this invocation). The inventory is what makes the
                // executable/interface pins checkable from a script.
                print_json(&netpolicy_json(&paths))?;
            } else {
                println!(
                    "table={} applied={} listeners={} violations={} detail={}",
                    scourge_core::netpolicy::TABLE,
                    report.ruleset_applied,
                    report.listeners.len(),
                    report.violations.len(),
                    report.apply_detail
                );
                for violation in &report.violations {
                    println!("VIOLATION {}", violation.detail);
                }
            }
            // Fail closed: 0 only when this invocation applied the ruleset and
            // the audit is clean; 2 means audit-only (ruleset not verified);
            // 3 means a violation or a failed/missing nft.
            if !report.violations.is_empty() {
                Ok(3)
            } else if report.ruleset_applied {
                Ok(0)
            } else if args.bool("apply") {
                Ok(3)
            } else {
                Ok(2)
            }
        }
        "audit" => {
            let limit = match args.flag("limit") {
                Some(value) => value.parse::<usize>().map_err(|_| {
                    anyhow::anyhow!("--limit must be a non-negative integer")
                })?,
                None => scourge_core::audit::DEFAULT_LIMIT,
            };
            // Read-only: the trail is never created, rotated or rewritten here.
            let (log, document) = scourge_core::audit::summary(&paths, limit);
            if args.bool("json") {
                print_json(&document)?;
            } else {
                for line in scourge_core::audit::render(&log) {
                    println!("{line}");
                }
                println!(
                    "count={} valid={} skipped={} status={}",
                    log.events.len(),
                    log.valid,
                    log.skipped,
                    document["status"].as_str().unwrap_or("ok")
                );
                if let Some(degraded) = document["degraded"].as_object() {
                    println!(
                        "degraded_transaction={} degraded_reason={}",
                        degraded["transaction"].as_str().unwrap_or(""),
                        degraded["reason"].as_str().unwrap_or("")
                    );
                }
                if log.skipped > 0 {
                    eprintln!(
                        "warning: skipped {} malformed line(s) in {}",
                        log.skipped,
                        paths.audit_events().display()
                    );
                }
            }
            Ok(0)
        }
        "support" => support_command(&paths, &args),
        "recover" => {
            let recovered = engine.recover()?;
            // Repair order (WS0 §4): the pending transaction first, then the
            // manager handoff. The replay takes the selector guard, so it never
            // races a mutator, and it is the only path that clears a fence.
            let replay = {
                let guard = MutationGuard::acquire_selector(&paths, "self-replay")?;
                let outcome = upgrade::replay(&paths)?;
                drop(guard);
                outcome
            };
            if args.bool("json") {
                print_json(&json!({"recovered": recovered, "replay": replay}))?;
            } else if recovered.is_empty() && replay.state == "idle" {
                println!("nothing to recover");
            } else {
                for line in recovered {
                    println!("{line}");
                }
                if replay.state != "idle" {
                    println!("{}", replay.line());
                }
            }
            Ok(0)
        }
        "config" => {
            let mut cfg = Config::load(&paths)?;
            let mut changed = false;
            if let Some(mode) = args.flag("set-package-mode") {
                if !matches!(mode, "permissioned" | "root") {
                    bail!("package mode must be permissioned or root");
                }
                cfg.package_mode = mode.to_string();
                changed = true;
            }
            if let Some(shell) = args.flag("root-shell") {
                cfg.root_shell = matches!(shell, "1" | "on" | "true" | "yes");
                changed = true;
            }
            if changed {
                if !args.bool("approve") {
                    bail!("refusing to change package config without --approve");
                }
                if cfg.package_mode == "root" && !args.bool("confirm-root") {
                    bail!("root mode requires --confirm-root and a parked vehicle");
                }
                let _guard = MutationGuard::acquire(&paths, "config")?;
                vehicle::check_park(&paths)?;
                cfg.save(&paths)?;
                notify_config_changed();
            }
            if args.bool("json") {
                print_json(&cfg)?;
            } else {
                println!("package_mode={}", cfg.package_mode);
                println!("root_shell={}", cfg.root_shell);
                println!("log_max_bytes={}", cfg.log_max_bytes);
            }
            Ok(0)
        }
        "probe-smack" => {
            let probe = builtin::smack_probe()?;
            if args.bool("json") {
                let value: serde_json::Map<String, serde_json::Value> = probe
                    .iter()
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect();
                print_json(&value)?;
            } else {
                for (k, v) in probe {
                    println!("{k}={v}");
                }
            }
            Ok(0)
        }
        "sign" => {
            let dir = require_bundle(&args)?;
            let key_id = args
                .flag("key-id")
                .ok_or_else(|| anyhow::anyhow!("--key-id is required"))?;
            let seed = args
                .flag("seed-hex")
                .ok_or_else(|| anyhow::anyhow!("--seed-hex is required"))?;
            let public = sign_bundle(Path::new(dir), key_id, seed)?;
            println!("public_key={public}");
            Ok(0)
        }
        "keygen" => {
            let (seed, public) = scourge_core::manifest::generate_signing_key();
            println!("private_seed_hex={seed}");
            println!("public_key_hex={public}");
            println!("Keep the seed offline; never commit it.");
            Ok(0)
        }
        "source" => source_command(&paths, &args),
        "self" => self_command(&paths, &args),
        "serve" => serve(&args, paths),
        other => {
            bail!("unknown command {other}; try --help");
        }
    }
}

/// `support bundle`: one allowlisted tar.gz. Nothing here reads owner data.
fn support_command(paths: &Paths, args: &Args) -> Result<i32> {
    let sub = args.positional.first().map(String::as_str).unwrap_or("");
    match sub {
        "bundle" => {
            let out = match args.flag("out") {
                Some(path) => PathBuf::from(path),
                None => PathBuf::from(format!(
                    "scourge-support-{}.tar.gz",
                    util::now_epoch()
                )),
            };
            let report = scourge_core::support::write(paths, &out)?;
            if args.bool("json") {
                print_json(&json!({
                    "path": report.path.display().to_string(),
                    "bytes": report.bytes,
                    "sha256": report.sha256,
                    "cap_bytes": scourge_core::support::CAP_BYTES,
                    "redactions": report.redactions,
                    "entries": report
                        .entries
                        .iter()
                        .map(|(name, bytes)| json!({"name": name, "bytes": bytes}))
                        .collect::<Vec<_>>(),
                }))?;
            } else {
                for line in report.render() {
                    println!("{line}");
                }
            }
            Ok(0)
        }
        other => bail!("unknown support subcommand {other}; try `support bundle`"),
    }
}

/// Manager self-management: `self status|install|rollback` (WS1a, first
/// slice).
///
/// `install` and `rollback` publish a generation and move the one selector;
/// they never restart a service, rewrite a unit file or call `systemctl`.
/// `status` and `rollback` skip the mutatability check so the manager stays
/// repairable while a pending transaction or a recovery marker refuses every
/// package mutation (WS1a §6); `install` takes the guard like any other
/// mutator.
fn self_command(paths: &Paths, args: &Args) -> Result<i32> {
    let sub = args
        .positional
        .first()
        .map(String::as_str)
        .unwrap_or("status");
    match sub {
        "status" => {
            let status = manager::status(paths);
            if args.bool("json") {
                print_json(&status)?;
            } else {
                println!("selection={}", status.selection);
                match &status.current {
                    Some(view) if view.verified => {
                        println!(
                            "current={} verified=true version={} commit={} build={} signature={}",
                            view.id, view.version, view.commit, view.build_id, view.signature
                        );
                        println!("bins={} units={}", view.bins.len(), view.units.len());
                    }
                    Some(view) => {
                        println!("current={} verified=false", view.id);
                        println!(
                            "current_error={}",
                            view.error.clone().unwrap_or_default()
                        );
                    }
                    None => println!("current=none"),
                }
                println!(
                    "factory={} pinned={}",
                    status.factory.dir, status.factory.pinned
                );
                if let Some(error) = &status.factory.error {
                    println!("factory_error={error}");
                }
                println!(
                    "generations={}",
                    if status.generations.is_empty() {
                        "none".to_string()
                    } else {
                        status.generations.join(",")
                    }
                );
                if let Some(reason) = &status.fallback_reason {
                    println!("fallback_reason={reason}");
                }
                println!("fence={}", status.fence);
                if let Some(journal) = &status.journal {
                    println!(
                        "journal_step={} journal_generation={} journal_previous={}",
                        journal.step.name(),
                        journal.generation,
                        if journal.prev_generation.is_empty() {
                            "factory"
                        } else {
                            journal.prev_generation.as_str()
                        }
                    );
                }
                if let Some(degraded) = &status.degraded {
                    println!(
                        "degraded={} degraded_reason={}",
                        degraded.generation, degraded.reason
                    );
                }
                let trail = scourge_core::audit::status(paths);
                if trail.degraded() {
                    println!(
                        "audit=degraded audit_transaction={} audit_reason={}",
                        trail.transaction, trail.reason
                    );
                } else {
                    println!("audit=ok");
                }
                println!("restart=pending");
            }
            Ok(0)
        }
        "install" => {
            let dir = args
                .positional
                .get(1)
                .map(String::as_str)
                .ok_or_else(|| manager::usage("self install needs a generation directory"))?;
            if !args.bool("approve") {
                let status = manager::status(paths);
                println!(
                    "selection={} current={}",
                    status.selection,
                    status
                        .current
                        .as_ref()
                        .map(|view| view.id.clone())
                        .unwrap_or_else(|| "none".to_string())
                );
                return Err(manager::refused(
                    "approval-required",
                    "refusing to install a manager generation without --approve",
                ));
            }
            let _guard = MutationGuard::acquire(paths, "self-install")?;
            let outcome = manager::install(paths, Path::new(dir))?;
            if args.bool("json") {
                print_json(&json!({
                    "status": "installed",
                    "generation": outcome.generation,
                    "previous": outcome.previous,
                    "dir": outcome.dir.display().to_string(),
                    "bins": outcome.bins,
                    "units": outcome.units,
                    "restart": "pending",
                }))?;
            } else {
                println!(
                    "status=installed generation={} previous={} dir={} bins={} restart=pending",
                    outcome.generation,
                    outcome
                        .previous
                        .clone()
                        .unwrap_or_else(|| "none".to_string()),
                    outcome.dir.display(),
                    outcome.bins
                );
            }
            Ok(0)
        }
        "rollback" => {
            if !args.bool("approve") {
                return Err(manager::refused(
                    "approval-required",
                    "refusing to switch the manager selector without --approve",
                ));
            }
            let _guard = MutationGuard::acquire_selector(paths, "self-rollback")?;
            let outcome = manager::rollback(paths)?;
            if args.bool("json") {
                print_json(&json!({
                    "status": "rolled-back",
                    "from": outcome.from,
                    "to": outcome.to,
                    "dir": outcome.dir.display().to_string(),
                    "restart": "pending",
                }))?;
            } else {
                println!(
                    "status=rolled-back from={} to={} dir={} restart=pending",
                    outcome.from,
                    outcome.to,
                    outcome.dir.display()
                );
            }
            Ok(0)
        }
        "apply" => {
            let dir = args
                .positional
                .get(1)
                .map(String::as_str)
                .ok_or_else(|| manager::usage("self apply needs a generation directory"))?;
            if !args.bool("approve") {
                let status = manager::status(paths);
                println!(
                    "selection={} current={}",
                    status.selection,
                    status
                        .current
                        .as_ref()
                        .map(|view| view.id.clone())
                        .unwrap_or_else(|| "none".to_string())
                );
                return Err(manager::refused(
                    "approval-required",
                    "refusing to switch the manager generation without --approve",
                ));
            }
            // The lock is held for the whole switch and dropped before the
            // restart: a systemd call must never wait on a dying holder.
            let guard = MutationGuard::acquire(paths, "self-apply")?;
            let outcome = upgrade::apply(&guard, Path::new(dir))?;
            drop(guard);
            let restart = upgrade::restart(paths)?;
            if args.bool("json") {
                let mut value = json!(outcome);
                value["restart"] = json!(restart);
                print_json(&value)?;
            } else {
                println!(
                    "status=applied generation={} previous={} dir={} handoff={} fence={} \
                     restart={} attempt_limit={}",
                    outcome.generation,
                    if outcome.previous.is_empty() {
                        "factory".to_string()
                    } else {
                        outcome.previous.clone()
                    },
                    outcome.dir,
                    outcome.handoff_id,
                    outcome.fence,
                    restart,
                    outcome.attempt_limit
                );
            }
            Ok(0)
        }
        "healthcheck" => {
            // Reachable while the fence is held: it is the only writer of a
            // healthy record, and the only caller that releases the fence.
            // `--budget` is the readiness clock the boot unit passes in; the
            // lock is taken per poll so a waiting probe never blocks recovery.
            let budget = number_flag(&args, "budget")?.unwrap_or(0);
            let interval = number_flag(&args, "interval-ms")?
                .unwrap_or(upgrade::HEALTH_INTERVAL_MS);
            let outcome = upgrade::healthcheck_wait(
                paths,
                std::time::Duration::from_secs(budget),
                std::time::Duration::from_millis(interval),
                std::env::var_os("SCOURGE_NO_SYSTEMD").is_none(),
            )?;
            if args.bool("json") {
                print_json(&outcome)?;
            } else {
                println!("{}", outcome.line());
            }
            if outcome.committed || (args.bool("if-pending") && outcome.is_idle()) {
                return Ok(0);
            }
            Ok(outcome.exit_code())
        }
        "revert" => {
            // The rollback unit's entry point: give up on the selection and put
            // the image-baked factory tree back, recording why. Reachable while
            // the fence is held, like `self rollback` (WS1a §6).
            if !args.bool("approve") {
                return Err(manager::refused(
                    "approval-required",
                    "refusing to revert the manager selection without --approve",
                ));
            }
            let reason = args.flag("reason").unwrap_or(upgrade::REVERT_REASON);
            let outcome = {
                let guard = MutationGuard::acquire_selector(paths, "self-revert")?;
                upgrade::revert_to_factory(&guard, reason)?
            };
            if args.bool("json") {
                print_json(&outcome)?;
            } else {
                println!("{}", outcome.line());
            }
            Ok(0)
        }
        other => Err(manager::usage(format!(
            "unknown self subcommand {other}; try status, install, apply, rollback, revert or \
             healthcheck"
        ))),
    }
}

/// `scourge-launch <role> [args...]`: the only path a unit execs. It resolves
/// `state/versions/current` and falls back to the factory tree, so every
/// generation change is one symlink rename and no unit file is ever rewritten.
///
/// `--resolve <role>` prints the chosen binary instead of exec'ing it, which is
/// how a test proves the fallback without replacing its own process.
fn launch_result(argv: Vec<String>) -> Result<i32> {
    let mut args = argv;
    if args.first().map(String::as_str) == Some("--ready") {
        // The readiness probe: what this boot's selector names and where the
        // handoff journal stands. 0 ready, 2 degraded — the healthcheck counts
        // the 200 only when the generation matches the selector's target.
        let paths = paths_from_env();
        let probe = upgrade::probe(&paths)?;
        println!("{}", serde_json::to_string(&probe)?);
        return Ok(if probe.ready { 0 } else { 2 });
    }
    if args.first().map(String::as_str) == Some("--resolve") {
        let role = args
            .get(1)
            .ok_or_else(|| manager::usage("scourge-launch --resolve needs a role"))?;
        let paths = paths_from_env();
        let resolution = manager::resolve(&paths)?;
        let target = manager::exec_target(&resolution, role)?;
        println!("{}", target.display());
        return Ok(0);
    }
    let role = match args.first() {
        Some(role) => role.clone(),
        None => {
            return Err(manager::usage(
                "scourge-launch needs a role: scourged, scourge-pkg, scourge-logd, \
                 scourge-micomd, scourge-recover or scourge-term",
            ))
        }
    };
    if role == manager::LAUNCHER {
        return Err(manager::refused(
            "recursion",
            "scourge-launch never execs itself",
        ));
    }
    let paths = paths_from_env();
    let resolution = manager::resolve(&paths)?;
    let target = manager::exec_target(&resolution, &role)?;
    // One generation per boot: the selector is read once, the attempt is
    // recorded for that generation, and every role of the handoff inherits the
    // same id, so a rename mid-boot cannot mix generations (WS1a §3).
    if let manager::Selection::Generation { id, .. } = &resolution.selection {
        match upgrade::record_attempt(&paths, id) {
            Ok(attempt) if attempt.counted => eprintln!(
                "scourge-launch: boot attempt {}/{} for {id}",
                attempt.attempts, attempt.limit
            ),
            Ok(_) => {}
            Err(error) => {
                // A full disk must not stop the unit from starting: warn and
                // boot, rather than leave the car without a manager.
                eprintln!("warning: {id} started without a recorded attempt: {error:#}");
            }
        }
        std::env::set_var("SCOURGE_GENERATION", id);
    }
    let rest: Vec<String> = args.drain(1..).collect();
    manager::exec_replace(&target, &rest)
}

/// Entry point for the `scourge-launch` binary. Uses the same stable exit
/// codes as the rest of the platform surface.
pub fn launch(argv: Vec<String>) -> i32 {
    exit_code(launch_result(argv))
}

/// Package sources: `source add|list|check|switch|reset`.
///
/// The index is discovery only; the pin written to `sources.lock` is what a
/// later install would use, and it is written only after the fetch resolves
/// and every digest verifies.
fn source_command(paths: &Paths, args: &Args) -> Result<i32> {
    let sub = args
        .positional
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| anyhow::anyhow!("source needs add, list, check, switch or reset"))?;
    match sub {
        "add" => source_add(paths, args),
        "list" => source_list(paths, args),
        "check" => source_check(paths, args),
        "switch" => {
            let id = source_id(args)?;
            let entry = source_entry(paths, id, args)?;
            let text = args.flag("ref").ok_or_else(|| {
                anyhow::anyhow!(
                    "source switch needs --ref tag:NAME|branch:NAME|commit:SHA|asset:RELEASE \
                     (or use `source reset {id}` for the index default)"
                )
            })?;
            let wanted = SourceRef::parse(text)?;
            source_pin(paths, args, &entry, wanted, "switch")
        }
        "reset" => {
            let id = source_id(args)?;
            if args.flag("ref").is_some() {
                bail!("source reset pins the index default; use `source switch --ref` instead");
            }
            let entry = source_entry(paths, id, args)?;
            let wanted = entry.source_ref.clone();
            source_pin(paths, args, &entry, wanted, "reset")
        }
        other => bail!("unknown source subcommand {other}; try --help"),
    }
}

fn index_path(paths: &Paths, args: &Args) -> PathBuf {
    args.flag("index")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.index_path())
}

fn parse_index_document(text: &str) -> Result<Index> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| anyhow::anyhow!("index-field: {error}"))?;
    if value.get("schema").is_some() {
        return Index::from_json(text);
    }
    let entry: IndexEntry = serde_json::from_str(text)
        .map_err(|error| anyhow::anyhow!("index-field: {error}"))?;
    Ok(Index::new(vec![entry]))
}

fn source_add(paths: &Paths, args: &Args) -> Result<i32> {
    let argument = args
        .positional
        .get(1)
        .map(|s| s.as_str())
        .ok_or_else(|| anyhow::anyhow!("source add needs an index document, an entry or a path"))?;
    let text = if argument.trim_start().starts_with('{') {
        argument.to_string()
    } else {
        fs::read_to_string(argument)
            .with_context(|| format!("cannot read {argument}"))?
    };
    let document = parse_index_document(&text)?;
    let path = index_path(paths, args);
    let mut index = Index::load(&path)?;
    let added = index.merge_with(&document, args.bool("replace"))?;
    if added.is_empty() {
        println!("no change: {} entries already indexed", document.packages.len());
    } else {
        index.save(&path)?;
        for entry in &added {
            println!(
                "added {:<20} {:<7} {:<16} {}",
                entry.id,
                entry.channel,
                entry.source_ref.to_string(),
                entry.repo
            );
        }
    }
    if args.bool("json") {
        print_json(&index)?;
    }
    Ok(0)
}

fn source_list(paths: &Paths, args: &Args) -> Result<i32> {
    let index = Index::load(&index_path(paths, args))?;
    let lock = SourceLock::load(&paths.sources_lock_path())?;
    if args.bool("json") {
        print_json(&json!({ "index": index, "lock": lock }))?;
        return Ok(0);
    }
    if index.packages.is_empty() {
        println!("index: no sources (use `source add`)");
    }
    for entry in &index.packages {
        let pin = lock.get(&entry.id, entry.channel);
        let pinned = match pin {
            Some(pin) => format!(
                "{} {}",
                &pin.resolved_commit[..pin.resolved_commit.len().min(7)],
                source::pin_id(pin).map(|id| id[..12].to_string()).unwrap_or_default()
            ),
            None => "unpinned".to_string(),
        };
        println!(
            "{:<20} {:<7} {:<16} {:<20} {}",
            entry.id,
            entry.channel,
            entry.source_ref.to_string(),
            pinned,
            entry.repo
        );
    }
    // A pin with no index entry is still reported: a switch may have pinned a
    // ref the index no longer advertises, and hiding it would be a lie.
    for pin in &lock.sources {
        if index.get(&pin.id, pin.channel).is_none() {
            println!(
                "{:<20} {:<7} {:<16} {:<20} {} (not in the index)",
                pin.id,
                pin.channel,
                pin.requested_ref.to_string(),
                &pin.resolved_commit[..pin.resolved_commit.len().min(7)],
                pin.repo
            );
        }
    }
    Ok(0)
}

fn source_id(args: &Args) -> Result<&str> {
    args.positional
        .get(1)
        .map(|s| s.as_str())
        .ok_or_else(|| anyhow::anyhow!("source {} needs a package id", args.positional[0]))
}

fn source_channel(args: &Args) -> Result<Channel> {
    Channel::parse(args.flag("channel").unwrap_or("stable"))
}

fn source_entry(paths: &Paths, id: &str, args: &Args) -> Result<IndexEntry> {
    let index = Index::load(&index_path(paths, args))?;
    let channel = source_channel(args)?;
    match index.get(id, channel) {
        Some(entry) => Ok(entry.clone()),
        None => {
            let known: Vec<String> = index
                .entries_for(id)
                .iter()
                .map(|entry| entry.channel.to_string())
                .collect();
            if known.is_empty() {
                bail!(
                    "index: `{id}` is not indexed; add its index entry first \
                     (`source list` shows what is indexed)"
                );
            }
            bail!(
                "index: `{id}` has no {} source (indexed channels: {})",
                channel,
                known.join(", ")
            );
        }
    }
}

fn fetch_options(paths: &Paths, args: &Args) -> Result<FetchOptions> {
    let depth = match args.flag("depth") {
        Some(text) => text
            .parse::<u32>()
            .with_context(|| format!("--depth `{text}` is not a number"))?,
        None => fetch::DEFAULT_DEPTH,
    };
    let timeout_secs = match args.flag("timeout") {
        Some(text) => text
            .parse::<u64>()
            .with_context(|| format!("--timeout `{text}` is not a number"))?,
        None => fetch::DEFAULT_TIMEOUT_SECS,
    };
    let asset_redirects = match args.flag("asset-redirects") {
        Some(text) => text
            .parse::<u32>()
            .with_context(|| format!("--asset-redirects `{text}` is not a number"))?,
        None => fetch::DEFAULT_ASSET_REDIRECTS,
    };
    Ok(FetchOptions {
        offline: args.bool("offline"),
        media: args.flag("media").map(PathBuf::from),
        cache: Some(
            args.flag("cache")
                .map(PathBuf::from)
                .unwrap_or_else(|| paths.source_cache()),
        ),
        depth,
        timeout_secs,
        asset_origins: args.values("asset-origin"),
        asset_redirects,
        ..FetchOptions::default()
    })
}

fn source_check(paths: &Paths, args: &Args) -> Result<i32> {
    let id = source_id(args)?;
    let entry = source_entry(paths, id, args)?;
    let opts = fetch_options(paths, args)?;
    let lock = SourceLock::load(&paths.sources_lock_path())?;
    let outcome = source::check_pin(&lock, &entry, &opts)?;
    if args.bool("json") {
        print_json(&outcome)?;
    } else {
        println!("{}", outcome.check.summary);
        if outcome.first_install {
            println!(
                "  repo-trust H1: first install from {}; the pin needs --allow-unsigned",
                entry.repo
            );
        }
        for warning in &outcome.warnings {
            println!("  note: {warning}");
        }
    }
    Ok(if outcome.check.kind == source::CheckKind::NoChange {
        0
    } else {
        10
    })
}

fn source_pin(
    paths: &Paths,
    args: &Args,
    entry: &IndexEntry,
    source_ref: SourceRef,
    verb: &str,
) -> Result<i32> {
    let opts = fetch_options(paths, args)?;
    let lock = SourceLock::load(&paths.sources_lock_path())?;
    // The default expectation is the pin as it stands when the command starts:
    // a writer that lands while this fetch runs makes the write fail instead of
    // being overwritten.
    let expected = match args.flag("expected-pin") {
        Some("none") => None,
        Some(text) if text.is_empty() => None,
        Some(text) => Some(text.to_string()),
        None => match lock.get(&entry.id, entry.channel) {
            Some(pin) => Some(source::pin_id(pin)?),
            None => None,
        },
    };
    let request = PinRequest {
        entry,
        source_ref,
        opts: &opts,
        expected_pin: expected.clone(),
        allow_unsigned: args.bool("allow-unsigned"),
        approve: args.bool("approve"),
    };
    let outcome = source::switch_pin(
        &paths.sources_lock_path(),
        &paths.sources_guard_path(),
        &paths.source_provenance_path(),
        request,
    )?;
    if args.bool("json") {
        print_json(&json!({
            "verb": verb,
            "check": outcome.check,
            "pin_id": outcome.pin_id,
            "previous_pin_id": outcome.previous_pin_id,
            "first_install": outcome.first_install,
            "trust": outcome.trust,
            "mode": outcome.mode,
            "warnings": outcome.warnings,
            "h1": outcome.h1,
        }))?;
    } else {
        println!("{}", outcome.check.summary);
        println!(
            "  pinned {} {} at {} (pin {})",
            entry.id,
            entry.channel,
            &outcome.check.current.commit[..outcome.check.current.commit.len().min(7)],
            &outcome.pin_id[..outcome.pin_id.len().min(12)]
        );
        println!("  {} version, source {}", verb, outcome.check.current.display_version);
        println!("  trust: {}", outcome.trust);
        if let Some(h1) = &outcome.h1 {
            println!("  H1 {} {}", h1.id, h1.title);
            println!("  {}", h1.body.replace('\n', "\n  "));
        }
        for warning in &outcome.warnings {
            println!("  note: {warning}");
        }
    }
    let _ = expected;
    Ok(0)
}

fn serve(_args: &Args, paths: Paths) -> Result<i32> {
    let bind = _args
        .flag("bind")
        .unwrap_or("127.0.0.1:8094")
        .to_string();
    scourge_core::netpolicy::validate_bind(&bind)?;
    let paths = Arc::new(paths);
    let gates = Arc::new(Gates::load(None)?);
    netpolicy_refresh(&paths);
    let worker_paths = Arc::clone(&paths);
    let worker_gates = Arc::clone(&gates);
    std::thread::spawn(move || job_worker(worker_paths, worker_gates));
    // The control route is loopback-only in the transport sense: a mode-0600
    // Unix socket, never the TCP listener. QML cannot reach it; a package
    // daemon bridges it (docs/26 §6).
    let control_paths = Arc::clone(&paths);
    let socket = paths.control_socket();
    let socket_for_log = socket.clone();
    let socket_for_log_line = socket.clone();
    std::thread::spawn(move || {
        if let Err(error) = http::serve_unix(&socket, 0o600, move |req, uid| {
            handle_control(&req, uid, &control_paths)
        }) {
            eprintln!("control route unavailable at {}: {error:#}", socket_for_log.display());
        }
    });
    eprintln!(
        "scourged {} serving on http://{} (state {}, control {})",
        scourge_core::PLATFORM_VERSION,
        bind,
        paths.root.display(),
        socket_for_log_line.display()
    );
    http::serve(&bind, move |req| handle_http(&req, &paths, &gates))
        .map(|_| 0)
        .map_err(|e| e.into())
}

/// `POST /v1/control` mints a one-shot capability; `POST /v1/control/redeem`
/// consumes it. Both hold the single mutation guard and re-read the registry
/// and the owning receipt, so a removal or transfer that lands in between
/// revokes the route. `peer_uid` is evidence, never identity: every package
/// daemon on the unit is root (docs/26 §3).
fn handle_control(req: &Request, peer_uid: Option<u32>, paths: &Paths) -> Response {
    let (status, mut value) = match handle_control_request(req, peer_uid, paths) {
        Ok(response) => match serde_json::from_slice::<serde_json::Value>(&response.body) {
            Ok(value) => (response.status, value),
            Err(_) => (response.status, json!({"ok": true})),
        },
        Err(error) => {
            if let Some(denial) = scourge_core::control::denial_of(&error) {
                (denial.http_status(), denial.to_json())
            } else if guard::refusal_of(&error).is_some() {
                let refusal = guard::refusal_of(&error).expect("checked above");
                (
                    refusal.http_status(),
                    guard::http_body(&error).unwrap_or_else(|| json!({"ok": false})),
                )
            } else if vehicle::is_park_refusal(&error) {
                (
                    403,
                    json!({
                        "ok": false,
                        "error": "not-parked",
                        "message": format!("{error:#}"),
                    }),
                )
            } else {
                (
                    400,
                    json!({
                        "ok": false,
                        "error": "invalid-request",
                        "message": format!("{error:#}"),
                    }),
                )
            }
        }
    };
    let outcome = value
        .get("error")
        .and_then(|value| value.as_str())
        .unwrap_or("ok")
        .to_string();
    if let Some(object) = value.as_object_mut() {
        object.insert("peer_uid".into(), json!(peer_uid));
        object.insert("peer_is_root".into(), json!(peer_uid == Some(0)));
    }
    scourge_core::control::audit(
        paths,
        &format!(
            "{} {} peer_uid={peer_uid:?} outcome={outcome}",
            req.method, req.path
        ),
    );
    Response::json(status, &value)
}

/// The dialer must be the socket's owner. In production the socket is root
/// owned and mode 0600, so this refuses every non-root account twice over; it
/// does not distinguish one package from another.
fn check_peer(paths: &Paths, peer_uid: Option<u32>) -> Result<()> {
    let owner = http::socket_owner(&paths.control_socket()).ok_or_else(|| {
        anyhow::anyhow!("the control socket is missing; the route cannot verify its owner")
    })?;
    match peer_uid {
        Some(uid) if uid == owner => Ok(()),
        Some(uid) => Err(scourge_core::control::Denial::peer_mismatch(uid, owner).into()),
        None => Err(scourge_core::control::Denial::peer_unknown(owner).into()),
    }
}

fn handle_control_request(
    req: &Request,
    peer_uid: Option<u32>,
    paths: &Paths,
) -> Result<Response> {
    check_peer(paths, peer_uid)?;
    handle_control_inner(req, paths)
}

fn handle_control_inner(req: &Request, paths: &Paths) -> Result<Response> {
    use scourge_core::control::{self, Counters, Intent, Target};

    #[derive(serde::Deserialize)]
    struct MintBody {
        host: String,
        id: String,
        #[serde(default)]
        value: Option<serde_json::Value>,
        #[serde(default)]
        run: bool,
        #[serde(default)]
        state_revision: String,
        #[serde(default)]
        core_rev: u64,
    }

    #[derive(serde::Deserialize)]
    struct RedeemBody {
        capability: control::Capability,
        #[serde(default)]
        value: Option<serde_json::Value>,
        #[serde(default)]
        run: bool,
        #[serde(default)]
        core_rev: u64,
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/control") => {
            let body: MintBody = req.json()?;
            let intent = Intent {
                value: body.value,
                run: body.run,
            };
            let target = Target::new(body.host, body.id);
            let counters = Counters::new(body.state_revision, body.core_rev);
            let guard = MutationGuard::acquire(paths, "control-mint")?;
            let capability = control::mint(paths, &guard, &target, &intent, &counters)?;
            Ok(Response::json(
                200,
                &json!({
                    "ok": true,
                    "capability": capability,
                    "state_revision": paths.registry_rev()?.to_string(),
                    "core_rev": counters.core_rev,
                    "expires_at": capability.expiry,
                }),
            ))
        }
        ("POST", "/v1/control/redeem") => {
            let body: RedeemBody = req.json()?;
            let intent = Intent {
                value: body.value,
                run: body.run,
            };
            let guard = MutationGuard::acquire(paths, "control-redeem")?;
            let redemption =
                control::redeem(paths, &guard, &body.capability, &intent, body.core_rev)?;
            Ok(Response::json(
                200,
                &json!({
                    "ok": true,
                    "redemption": redemption,
                    "state_revision": paths.registry_rev()?.to_string(),
                    "core_rev": body.core_rev,
                }),
            ))
        }
        ("GET", "/v1/health") => Ok(Response::json(
            200,
            &json!({
                "ok": true,
                "version": scourge_core::PLATFORM_VERSION,
                "state_revision": paths.registry_rev()?.to_string(),
                "socket": paths.control_socket(),
                "capability_ttl_seconds": control::CAPABILITY_TTL_SECONDS,
                "scope": "registration-correctness",
            }),
        )),
        _ => Ok(Response::error(404, "no such control endpoint")),
    }
}

fn job_worker(paths: Arc<Paths>, gates: Arc<Gates>) {
    let engine = Engine::new(&paths);
    match engine.recover() {
        Ok(_) => {
            // `recover` cleared `recovery.marker` itself, and only after it
            // verified. Nothing here deletes it.
            let _ = recover_jobs(&paths);
        }
        Err(error) => {
            // The marker keeps its reason and every mutator is refused with
            // `recovery-required` until an owner's repair verifies, so the
            // worker does not process jobs either.
            eprintln!("recovery required: {error:#}");
            return;
        }
    }
    loop {
        if let Ok(jobs) = Job::list(&paths) {
            for job in jobs.into_iter().filter(|j| j.status == "pending") {
                let _ = run_job(&paths, &gates, &job.id);
                netpolicy_refresh(&paths);
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Recover jobs that were running when the daemon stopped. A running job is
/// never auto-replayed: it is promoted to `ok` only when a matching committed
/// receipt proves the prior transaction completed, otherwise it is failed as
/// ambiguous.
pub fn recover_jobs(paths: &Paths) -> Result<Vec<Job>> {
    let mut out = Vec::new();
    for mut job in Job::list(paths)? {
        if job.status != "running" {
            continue;
        }
        let bundle_id = Bundle::open(Path::new(&job.bundle))
            .ok()
            .map(|bundle| bundle.manifest.id);
        let committed = match (bundle_id, last_receipt(paths)?) {
            (Some(id), Some(receipt)) => {
                receipt.status == "ok"
                    && receipt.package == id
                    && receipt.finished_at >= job.started_at.unwrap_or(0)
            }
            _ => false,
        };
        if committed {
            let receipt = last_receipt(paths)?.expect("checked above");
            job.receipt_id = Some(receipt.transaction.clone());
            job.changed = receipt.changed.clone();
            job.unchanged = receipt.unchanged.clone();
            job.rolled_back = receipt.rolled_back.clone();
            job.soft_warnings.extend(receipt.soft_warnings.iter().cloned());
            job.reboot_required = receipt.requires_reboot;
            job.receipt = Some(receipt);
            job.error = None;
            job.phase("apply", "ok", "recovered committed transaction");
            job.phase("finalize", "ok", "recovered without replay");
            job.finish("ok");
        } else {
            let detail =
                "recovery ambiguous: no committed transaction receipt; refusing to auto-replay";
            job.error = Some(detail.into());
            job.phase("apply", "failed", detail);
            job.finish("failed");
        }
        job.completion_seq = paths.next_completion_seq()?;
        job.save(paths)?;
        let _ = fs::remove_dir_all(paths.jobs().join(&job.id).join("bundle"));
        out.push(job);
    }
    Ok(out)
}

/// Execute one queued job. A failed apply is represented in the returned job
/// (`status: failed` + `error`), not as an Err; Err is only a store/read fault.
pub fn run_job(paths: &Paths, gates: &Gates, job_id: &str) -> Result<Job> {
    let mut job = Job::load(paths, job_id)?
        .ok_or_else(|| anyhow::anyhow!("no such job: {job_id}"))?;
    if job.status != "pending" {
        // Running jobs are never replayed here; startup recovery decides
        // whether a prior transaction is proven committed or ambiguous.
        return Ok(job);
    }
    // One guard for the whole execution. A refusal is not a job failure: the
    // job stays queued so that the owner's repair is enough to let it run.
    let guard = match MutationGuard::acquire(paths, "job-execute") {
        Ok(guard) => guard,
        Err(error) => {
            let detail = format!("blocked: {error:#}");
            let already = job
                .phases
                .iter()
                .any(|phase| phase.name == "load" && phase.detail == detail);
            if !already {
                job.phase("load", "pending", &detail);
                job.save(paths)?;
            }
            return Ok(job);
        }
    };
    job.status = "running".into();
    job.started_at = Some(util::now_epoch());
    job.phase("load", "running", "");
    job.save(paths)?;
    let started_at = job.started_at.unwrap_or_else(util::now_epoch);

    let outcome = (|| -> Result<(scourge_core::transaction::Plan, Receipt)> {
        let bundle = Bundle::open(Path::new(&job.bundle))?;
        let trust = trust_decision(&bundle, &paths.trust(), job.allow_unsigned)?;
        if !job.trust_decision.is_empty() && job.trust_decision != trust {
            return Err(stale_plan("trust decision changed since the job was accepted"));
        }
        let installed = Installed::load(paths, &bundle.manifest.id)?;
        let plan = build_plan_with(&bundle, gates, paths, installed.as_ref(), &trust, None)?;
        job.phase("load", "ok", "");
        job.phase("consent", "running", "");
        if job.plan_id != plan.plan_id
            || job.plan_sha256 != plan.plan_sha256
            || job.consent_fp != plan.consent_fp
        {
            return Err(stale_plan(
                "plan or consent fingerprint changed since the job was accepted",
            ));
        }
        let consent = Consent {
            plan_id: job.plan_id.clone(),
            consent_fp: job.consent_fp.clone(),
            accepted_warnings: job.accepted_warnings.clone(),
            accepted_warning_ids: job.accepted_warning_ids.clone(),
            confirm_h1: job.confirm_h1,
        };
        validate_accepted(&plan.warnings, &consent)?;
        job.phase("consent", "ok", "");
        job.phase("apply", "running", "");
        let receipt = Engine::with_guard(paths, &guard).apply_consented(&plan, &consent)?;
        job.phase("apply", "ok", "");
        job.phase("finalize", "running", "");
        Ok((plan, receipt))
    })();

    job.updated = util::now_epoch();
    match outcome {
        Ok((plan, receipt)) => {
            job.receipt_id = Some(receipt.transaction.clone());
            job.changed = receipt.changed.clone();
            job.unchanged = receipt.unchanged.clone();
            job.rolled_back = receipt.rolled_back.clone();
            job.soft_warnings = plan
                .warnings
                .iter()
                .filter(|w| !w.accept_required)
                .map(|w| w.id.clone())
                .collect();
            job.soft_warnings.extend(receipt.soft_warnings.iter().cloned());
            job.reboot_required = receipt.requires_reboot;
            job.receipt = Some(receipt);
            job.error = None;
            job.phase("finalize", "ok", "");
            job.finish("ok");
        }
        Err(error) => {
            let stale = is_stale_plan(&error);
            let mut detail = format!("{error:#}");
            if stale {
                detail = format!("{detail}; refusing to auto-replay, re-plan and re-consent");
            }
            job.phase("apply", "failed", &detail);
            if let Ok(Some(receipt)) = last_receipt(paths) {
                if receipt.status == "failed" && receipt.finished_at >= started_at {
                    job.unchanged = receipt.unchanged.clone();
                    job.rolled_back = receipt.rolled_back.clone();
                    job.soft_warnings.extend(receipt.soft_warnings.iter().cloned());
                    job.receipt_id = Some(receipt.transaction.clone());
                }
            }
            job.error = Some(detail);
            job.finish("failed");
        }
    }
    job.completion_seq = paths.next_completion_seq()?;
    job.save(paths)?;
    let _ = fs::remove_dir_all(paths.jobs().join(&job.id).join("bundle"));
    Ok(job)
}

fn notify_config_changed() {
    if std::env::var_os("SCOURGE_NO_SYSTEMD").is_some() {
        return;
    }
    let _ = std::process::Command::new("systemctl")
        .args(["try-restart", "scourge-micomd.service"])
        .status();
}

fn dir_size(path: &Path) -> Result<u64> {
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            total = total.saturating_add(dir_size(&entry.path())?);
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

fn stage_bundle(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;
    for entry in fs::read_dir(source)
        .with_context(|| format!("cannot read bundle {}", source.display()))?
    {
        let entry = entry?;
        let src = entry.path();
        let dst = destination.join(entry.file_name());
        let meta = fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            bail!("bundle contains a symlink: {}", src.display());
        } else if meta.is_dir() {
            stage_bundle(&src, &dst)?;
        } else if meta.is_file() {
            fs::copy(&src, &dst)
                .with_context(|| format!("cannot stage {}", src.display()))?;
            let f = fs::File::open(&dst)?;
            f.sync_all()?;
        } else {
            bail!("bundle contains a special file: {}", src.display());
        }
    }
    scourge_core::util::fsync_dir(destination)?;
    Ok(())
}

fn state_revision(paths: &Paths) -> u64 {
    paths.registry_rev().unwrap_or(0)
}

fn with_state_revision<T: serde::Serialize>(value: &T, paths: &Paths) -> serde_json::Value {
    let mut value = serde_json::to_value(value).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("state_revision".into(), json!(state_revision(paths)));
    }
    value
}

/// The owner-facing view of docs/28: what the platform approved, what the
/// last audit saw, and whether the ruleset is actually loaded.
fn netpolicy_json(paths: &Paths) -> serde_json::Value {
    use scourge_core::netpolicy::{ListenScope, INVENTORY, PLATFORM_EXCEPTIONS, TABLE};
    let report = scourge_core::netpolicy::load_report(paths);
    let inventory: Vec<serde_json::Value> = INVENTORY
        .iter()
        .map(|entry| {
            json!({
                "owner": entry.owner,
                "unit": entry.unit,
                "executable": entry.executable,
                "protocol": entry.protocol,
                "interface": entry.interface,
                "address": entry.address,
                "port": entry.port,
                "scope": match entry.scope {
                    ListenScope::Loopback => "loopback",
                    ListenScope::Lan => "lan",
                },
                "rationale": entry.rationale,
            })
        })
        .collect();
    let exceptions: Vec<serde_json::Value> = PLATFORM_EXCEPTIONS
        .iter()
        .map(|exception| {
            json!({
                "owner": exception.owner,
                "protocol": exception.protocol,
                "interface": exception.interface,
                "port": exception.port,
                "rationale": exception.rationale,
            })
        })
        .collect();
    json!({
        // Fail closed: `ok` needs an applied ruleset and a clean audit.
        "ok": report.as_ref().map(|r| r.ok()).unwrap_or(false),
        "audit_clean": report.as_ref().map(|r| r.audit_clean()).unwrap_or(false),
        "table": TABLE,
        "ruleset_applied": report.as_ref().map(|r| r.ruleset_applied).unwrap_or(false),
        "inventory": inventory,
        "platform_exceptions": exceptions,
        "report": report,
        "state_revision": state_revision(paths),
    })
}

/// A browser `Origin` is trusted only when it is exactly a loopback HTTP
/// origin: `http://127.0.0.1`, `http://localhost` or `http://[::1]`, each with
/// an optional all-digit port and nothing else (no userinfo, path or suffix).
fn origin_allowed(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    if rest.is_empty() || rest.chars().any(|c| matches!(c, '@' | '/' | '?' | '#')) {
        return false;
    }
    let (host, port): (&str, Option<&str>) = if let Some(after) = rest.strip_prefix('[') {
        let Some(end) = after.find(']') else {
            return false;
        };
        let tail = &after[end + 1..];
        if tail.is_empty() {
            (&after[..end], None)
        } else if let Some(digits) = tail.strip_prefix(':') {
            (&after[..end], Some(digits))
        } else {
            return false;
        }
    } else {
        match rest.rsplit_once(':') {
            Some((host, digits)) => (host, Some(digits)),
            None => (rest, None),
        }
    };
    let host_ok = match host {
        "127.0.0.1" | "::1" => true,
        _ => host.eq_ignore_ascii_case("localhost"),
    };
    let port_ok = match port {
        None => true,
        Some(digits) => !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()),
    };
    !host.is_empty() && host_ok && port_ok
}

fn origin_response(req: &Request) -> Option<Response> {
    req.headers
        .get("origin")
        .filter(|origin| !origin_allowed(origin))
        .map(|_| {
            Response::json(
                403,
                &json!({
                    "ok": false,
                    "error": "cross_origin",
                    "message": "cross-origin browser requests are not allowed",
                }),
            )
        })
}

fn stale_response(error: &anyhow::Error) -> Response {
    Response::json(
        409,
        &json!({
            "ok": false,
            "error": "stale_plan",
            "message": format!("{error:#}"),
        }),
    )
}

fn handle_http(req: &Request, paths: &Paths, gates: &Gates) -> Response {
    dispatch(req, paths, gates, &Engine::new(paths))
}

/// The one response exit: origin first, then the route's typed refusals in
/// the order the guard, Park and service arms expect, then the generic 400.
fn dispatch(req: &Request, paths: &Paths, gates: &Gates, engine: &Engine<'_>) -> Response {
    let mut resp = match origin_response(req) {
        Some(resp) => resp,
        None => match handle_http_inner_with(req, paths, gates, engine) {
            Ok(resp) => resp,
            Err(e) if is_stale_plan(&e) => stale_response(&e),
            Err(e) if guard::refusal_of(&e).is_some() => {
                let refusal = guard::refusal_of(&e).expect("checked above");
                Response::json(
                    refusal.http_status(),
                    &guard::http_body(&e).unwrap_or_else(|| json!({"ok": false})),
                )
            }
            Err(e) if vehicle::is_park_refusal(&e) => Response::json(
                403,
                &json!({
                    "ok": false, "error": "not_parked", "message": format!("{e:#}"),
                }),
            ),
            Err(e) if service::refusal_of(&e).is_some() => {
                service::refusal_of(&e).expect("checked above").response()
            }
            Err(e) => Response::error(400, &format!("{e:#}")),
        },
    };
    if !resp
        .headers
        .iter()
        .any(|(name, _)| name == "X-SCOURGE-State-Revision")
    {
        resp.headers.push((
            "X-SCOURGE-State-Revision".to_string(),
            state_revision(paths).to_string(),
        ));
    }
    resp
}

fn plan_for_request(
    bundle_path: &str,
    allow_unsigned: bool,
    paths: &Paths,
    gates: &Gates,
) -> Result<(scourge_core::transaction::Plan, String)> {
    let bundle = open_web_bundle(bundle_path)?;
    let trust = trust_decision(&bundle, &paths.trust(), allow_unsigned)?;
    let installed = Installed::load(paths, &bundle.manifest.id)?;
    let plan = build_plan_with(&bundle, gates, paths, installed.as_ref(), &trust, None)?;
    Ok((plan, trust))
}

#[cfg(test)]
fn handle_http_inner(req: &Request, paths: &Paths, gates: &Gates) -> Result<Response> {
    handle_http_inner_with(req, paths, gates, &Engine::new(paths))
}

fn handle_http_inner_with(
    req: &Request,
    paths: &Paths,
    gates: &Gates,
    engine: &Engine<'_>,
) -> Result<Response> {
    if req.path.starts_with("/jobs/") && req.method == "DELETE" {
        return Ok(Response::error(405, "job cancellation is not supported"));
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => Ok(Response::json(
            200,
            &scourge_core::support::health_document(paths)?,
        )),
        ("GET", "/packages") => Ok(Response::json(200, &engine.list()?)),
        ("GET", "/config") => Ok(Response::json(
            200,
            &with_state_revision(&Config::load(paths)?, paths),
        )),
        ("POST", "/config") => {
            #[derive(serde::Deserialize)]
            struct Body {
                package_mode: Option<String>,
                root_shell: Option<bool>,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                confirm_root: bool,
                #[serde(default)]
                reauth: String,
            }
            let body: Body = req.json()?;
            if !body.approve {
                return Ok(Response::error(403, "explicit approval is required"));
            }
            if body.package_mode.as_deref() == Some("root")
                && (!body.confirm_root || body.reauth.trim().is_empty())
            {
                return Ok(Response::error(
                    403,
                    "root mode requires confirm_root and a non-empty owner confirmation",
                ));
            }
            let mut cfg = Config::load(paths)?;
            if let Some(mode) = body.package_mode {
                if !matches!(mode.as_str(), "permissioned" | "root") {
                    return Ok(Response::error(400, "package_mode must be permissioned or root"));
                }
                cfg.package_mode = mode;
            }
            if let Some(shell) = body.root_shell {
                cfg.root_shell = shell;
            }
            let _guard = MutationGuard::acquire(paths, "config")?;
            vehicle::check_park(paths).map_err(anyhow::Error::new)?;
            cfg.save(paths)?;
            notify_config_changed();
            Ok(Response::json(
                200,
                &with_state_revision(&cfg, paths),
            ))
        }
        ("GET", "/plan") => {
            let (plan, _) = plan_for_request(
                req.param("bundle").unwrap_or(""),
                req.param("allow_unsigned") == Some("1"),
                paths,
                gates,
            )?;
            Ok(Response::json(200, &with_state_revision(&plan.view(), paths)))
        }
        ("POST", "/plan") => {
            #[derive(serde::Deserialize)]
            struct Body {
                bundle: String,
                #[serde(default)]
                allow_unsigned: bool,
            }
            let body: Body = req.json()?;
            let (plan, _) = plan_for_request(&body.bundle, body.allow_unsigned, paths, gates)?;
            Ok(Response::json(200, &with_state_revision(&plan.view(), paths)))
        }
        ("POST", "/apply") => {
            #[derive(serde::Deserialize)]
            struct Body {
                bundle: String,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                allow_unsigned: bool,
                #[serde(default)]
                plan_id: String,
                #[serde(default)]
                consent_fp: String,
                #[serde(default)]
                accept_warnings: Vec<String>,
                #[serde(default)]
                accepted_warning_ids: Vec<String>,
                #[serde(default)]
                confirm_h1: bool,
            }
            let body: Body = req.json()?;
            if !body.approve {
                return Ok(Response::error(403, "explicit approval is required"));
            }
            let (plan, _) = plan_for_request(&body.bundle, body.allow_unsigned, paths, gates)?;
            let mut consent = request_consent(
                &plan.warnings,
                &body.accept_warnings,
                &body.accepted_warning_ids,
                body.confirm_h1,
            )
            .map_err(|e| anyhow::anyhow!("consent rejected: {e:#}"))?;
            consent.plan_id = body.plan_id;
            consent.consent_fp = body.consent_fp;
            if consent.consent_fp.is_empty()
                && plan.hard_warning_ids().is_empty()
                && consent.accepted_warnings.is_empty()
                && consent.accepted_warning_ids.is_empty()
            {
                // Nothing to accept: a plan without hard warnings has no
                // consent basis to compare, so its own fingerprint is current.
                // Schema 1 is never in this branch — it always carries the
                // unsigned (or signed) trust decision as an H1.
                consent.plan_id = plan.plan_id.clone();
                consent.consent_fp = plan.consent_fp.clone();
            }
            validate_accepted(&plan.warnings, &consent)
                .map_err(|e| anyhow::anyhow!("consent rejected: {e:#}"))?;
            let receipt = engine.apply_consented(&plan, &consent)?;
            netpolicy_refresh(paths);
            Ok(Response::json(200, &with_state_revision(&receipt, paths)))
        }
        ("POST", "/migrate") => {
            // CLI/HTTP parity: the same request builds the same plan, the same
            // consent rules apply, and a dry run returns the same document the
            // CLI prints. Without `approve` nothing is written and no guard is
            // taken.
            #[derive(serde::Deserialize)]
            struct Body {
                legacy: String,
                bundle: String,
                catalog: String,
                catalog_sha256: String,
                #[serde(default)]
                allow_unsigned: bool,
                #[serde(default)]
                restore_source: Option<String>,
                #[serde(default)]
                restore_sha256: Option<String>,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                plan_id: String,
                #[serde(default)]
                consent_fp: String,
                #[serde(default)]
                accept_warnings: Vec<String>,
                #[serde(default)]
                accepted_warning_ids: Vec<String>,
                #[serde(default)]
                confirm_h1: bool,
            }
            let body: Body = req.json()?;
            let request = MigrationRequest {
                legacy_id: body.legacy,
                bundle: body.bundle,
                catalog: body.catalog,
                catalog_sha256: body.catalog_sha256,
                allow_unsigned: body.allow_unsigned,
                restore_source: body.restore_source,
                restore_sha256: body.restore_sha256,
                approve: body.approve,
            };
            let plan = migrate::plan(paths, gates, &request)?;
            if !request.approve {
                return Ok(Response::json(
                    200,
                    &with_state_revision(&migrate::view(&plan)?, paths),
                ));
            }
            let mut consent = match request_consent(
                &plan.warnings,
                &body.accept_warnings,
                &body.accepted_warning_ids,
                body.confirm_h1,
            ) {
                Ok(consent) => consent,
                Err(e) => {
                    return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
                }
            };
            consent.plan_id = body.plan_id;
            consent.consent_fp = body.consent_fp;
            if let Err(e) = validate_accepted(&plan.warnings, &consent) {
                return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
            }
            let receipt = migrate::apply(paths, gates, &request, &consent)?;
            netpolicy_refresh(paths);
            Ok(Response::json(200, &with_state_revision(&receipt, paths)))
        }
        ("GET", "/netpolicy") => Ok(Response::json(200, &netpolicy_json(paths))),
        ("GET", "/jobs") => {
            let jobs = Job::list(paths)?;
            Ok(Response::json(
                200,
                &json!({
                    "jobs": jobs,
                    "completion_seq": paths.completion_seq()?,
                    "state_revision": state_revision(paths),
                }),
            ))
        }
        ("GET", path) if path.starts_with("/jobs/") => {
            let id = &path["/jobs/".len()..];
            let Some(job) = Job::load(paths, id)? else {
                return Ok(Response::error(404, "no such job"));
            };
            Ok(Response::json(200, &with_state_revision(&job, paths)))
        }
        ("POST", "/jobs") => {
            #[derive(serde::Deserialize)]
            struct Body {
                bundle: String,
                #[serde(default)]
                plan_id: String,
                #[serde(default)]
                consent_fp: String,
                #[serde(default)]
                accept_warnings: Vec<String>,
                #[serde(default)]
                accepted_warning_ids: Vec<String>,
                #[serde(default)]
                confirm_h1: bool,
                #[serde(default)]
                allow_unsigned: bool,
            }
            let body: Body = req.json()?;
            if body.consent_fp.is_empty() {
                return Ok(Response::json(
                    400,
                    &json!({"ok": false, "error": "missing_consent", "message": "consent_fp is required"}),
                ));
            }
            // The parked gate is checked before any plan/consent comparison:
            // a driving or unknown vehicle must not learn or influence the
            // consent status.
            let _accept_lock = util::exclusive_lock(&paths.jobs().join("accept.lock"))?;
            // Accepting a job is a mutation: it is refused while a pending
            // transaction or an unfinished recovery exists, under the same
            // guard the job's execution takes.
            let _guard = MutationGuard::acquire(paths, "job-accept")?;
            vehicle::check_park(paths).map_err(anyhow::Error::new)?;
            if let Some(active) = Job::active(paths)? {
                return Ok(Response::json(
                    409,
                    &json!({"ok": false, "error": "job_active", "job_id": active.id}),
                ));
            }
            let (plan, trust) =
                plan_for_request(&body.bundle, body.allow_unsigned, paths, gates)?;
            if (!body.plan_id.is_empty() && body.plan_id != plan.plan_id)
                || body.consent_fp != plan.consent_fp
            {
                return Ok(stale_response(&stale_plan(
                    "plan or consent fingerprint changed since the client planned",
                )));
            }
            let consent = match request_consent(
                &plan.warnings,
                &body.accept_warnings,
                &body.accepted_warning_ids,
                body.confirm_h1,
            ) {
                Ok(consent) => consent,
                Err(e) => {
                    return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
                }
            };
            if let Err(e) = validate_accepted(&plan.warnings, &consent) {
                return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
            }
            if plan.mutations.is_empty() && !plan.protected {
                return Ok(Response::error(409, "nothing to do for this bundle"));
            }
            let id = new_job_id();
            let need = dir_size(Path::new(&body.bundle))? + 8 * 1024 * 1024;
            let (free, _) = util::free_space(&paths.jobs())?;
            if free < need {
                return Ok(Response::error(
                    507,
                    &format!(
                        "not enough local space to stage the bundle: need {need} bytes, {free} free"
                    ),
                ));
            }
            let staged = paths.jobs().join(&id).join("bundle");
            stage_bundle(Path::new(&body.bundle), &staged)?;
            let job = Job::new(
                id,
                staged.to_string_lossy().to_string(),
                body.allow_unsigned,
                &plan.plan_id,
                &plan.plan_sha256,
                &plan.consent_fp,
                &consent.accepted_warnings,
                &consent.accepted_warning_ids,
                body.confirm_h1,
                &trust,
            );
            job.save(paths)?;
            Ok(Response::json(
                202,
                &json!({"job": job, "state_revision": state_revision(paths)}),
            ))
        }
        ("POST", "/ui/seen") => {
            #[derive(serde::Deserialize)]
            struct Body {
                last_seen_seq: u64,
            }
            let body: Body = req.json()?;
            let current = paths.completion_seq()?;
            let seen = UiSeen {
                last_seen_seq: body.last_seen_seq.min(current),
                updated: util::now_epoch(),
            };
            seen.save(paths)?;
            Ok(Response::json(
                200,
                &json!({
                    "ok": true,
                    "last_seen_seq": seen.last_seen_seq,
                    "completion_seq": current,
                    "state_revision": state_revision(paths),
                }),
            ))
        }
        ("GET", "/ui/contributions") => {
            let host = req.param("host").unwrap_or("");
            if !matches!(host, "tweaks" | "network") {
                return Ok(Response::error(
                    400,
                    "host must be `tweaks` or `network`",
                ));
            }
            let path = paths.registry_path(host);
            if !path.is_file() {
                return Ok(Response::error(
                    404,
                    "the contribution registry has not been published yet",
                ));
            }
            let document: serde_json::Value =
                serde_json::from_slice(&fs::read(&path)?)?;
            let mut response = Response::json(200, &document);
            if let Some(revision) = document.get("state_revision").and_then(|v| v.as_str()) {
                response.headers.push((
                    "X-SCOURGE-State-Revision".to_string(),
                    revision.to_string(),
                ));
            }
            Ok(response)
        }
        ("GET", "/layout/tiles") => {
            let revision = paths.registry_rev()?;
            let document = scourge_core::layout::document(paths, revision)?;
            let mut response = Response::json(200, &document);
            response.headers.push((
                "X-SCOURGE-State-Revision".to_string(),
                document.revision.to_string(),
            ));
            Ok(response)
        }
        ("GET", "/layout/rev") => Ok(Response::json(
            200,
            &json!({"revision": paths.registry_rev()?}),
        )),
        ("POST", "/layout/rebuild") => {
            let _guard = MutationGuard::acquire(paths, "layout-rebuild")?;
            let revision = paths.bump_registry_rev()?;
            scourge_core::registry::publish(paths, revision)?;
            scourge_core::layout::publish(paths, revision)?;
            let document = scourge_core::layout::document(paths, revision)?;
            let mut response = Response::json(200, &document);
            response.headers.push((
                "X-SCOURGE-State-Revision".to_string(),
                revision.to_string(),
            ));
            Ok(response)
        }
        ("GET", "/receipts/last") => {
            let receipt = last_receipt(paths)?;
            Ok(Response::json(
                200,
                &json!({"receipt": receipt, "state_revision": state_revision(paths)}),
            ))
        }
        // TODO(#10): populate the platform vehicle state from the native
        // MICOM/CAN gear source here. Until then vehicle.rs returns the
        // temporary SCOURGE_ASSUME_PARKED placeholder.
        ("GET", "/vehicle") => {
            let vehicle = vehicle::read(paths);
            let mut value = vehicle.to_json();
            value["state_revision"] = json!(state_revision(paths));
            Ok(Response::json(200, &value))
        }
        ("POST", "/remove") => {
            // CLI/HTTP parity: a migrated receipt goes through the same ordered
            // inverse with the same consent document, and a dry run returns the
            // document the CLI prints. An ordinary removal keeps its
            // `approve`-only contract.
            #[derive(serde::Deserialize)]
            struct Body {
                id: String,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                allow_unsigned: bool,
                #[serde(default)]
                plan_id: String,
                #[serde(default)]
                consent_fp: String,
                #[serde(default)]
                accept_warnings: Vec<String>,
                #[serde(default)]
                accepted_warning_ids: Vec<String>,
                #[serde(default)]
                confirm_h1: bool,
            }
            let body: Body = req.json()?;
            let installed = Installed::load(paths, &body.id)?;
            let migrated = installed
                .as_ref()
                .is_some_and(|receipt| receipt.migration.is_some());
            if !migrated {
                if !body.approve {
                    return Ok(Response::error(403, "explicit approval is required"));
                }
                let receipt = engine.remove(&body.id)?;
                netpolicy_refresh(paths);
                return Ok(Response::json(200, &with_state_revision(&receipt, paths)));
            }
            let request = RemoveRequest {
                package: body.id,
                allow_unsigned: body.allow_unsigned,
                approve: body.approve,
            };
            let plan = remove_migrated::plan(paths, gates, &request)?;
            if !request.approve {
                return Ok(Response::json(
                    200,
                    &with_state_revision(&remove_migrated::view(&plan)?, paths),
                ));
            }
            let mut consent = match request_consent(
                &plan.warnings,
                &body.accept_warnings,
                &body.accepted_warning_ids,
                body.confirm_h1,
            ) {
                Ok(consent) => consent,
                Err(e) => {
                    return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
                }
            };
            consent.plan_id = body.plan_id;
            consent.consent_fp = body.consent_fp;
            if let Err(e) = validate_accepted(&plan.warnings, &consent) {
                return Ok(Response::error(403, &format!("consent rejected: {e:#}")));
            }
            let receipt = remove_migrated::apply(paths, gates, &request, &consent)?;
            netpolicy_refresh(paths);
            Ok(Response::json(200, &with_state_revision(&receipt, paths)))
        }
        ("POST", "/service") => {
            #[derive(serde::Deserialize)]
            struct Body {
                #[serde(default)]
                id: String,
                #[serde(default)]
                action: String,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                unit: String,
            }
            let body: Body = req
                .json()
                .map_err(|e| service::bad_request(format!("invalid JSON body: {e:#}")))?;
            if !body.approve {
                return Err(service::Refusal::ApprovalRequired.into());
            }
            let action = service::Action::parse(&body.action)
                .ok_or_else(|| service::bad_request("action must be `start` or `stop`"))?;
            let request = service::Request {
                id: body.id,
                action,
                unit: if body.unit.is_empty() {
                    None
                } else {
                    Some(body.unit)
                },
            };
            let outcome = service::control(paths, engine, &request)?;
            Ok(Response::json(200, &with_state_revision(&outcome, paths)))
        }
        ("GET", "/adopt") => {
            let legacy_id = req.param("legacy_id").unwrap_or("");
            let result = scourge_core::adopt::adopt(paths, legacy_id, false)?;
            Ok(Response::json(200, &result))
        }
        ("POST", "/adopt") => {
            #[derive(serde::Deserialize)]
            struct Body {
                legacy_id: String,
                #[serde(default)]
                approve: bool,
            }
            let body: Body = req.json()?;
            if !body.approve {
                return Ok(Response::error(403, "explicit approval is required"));
            }
            let result = scourge_core::adopt::adopt(paths, &body.legacy_id, true)?;
            Ok(Response::json(200, &with_state_revision(&result, paths)))
        }
        ("GET", "/status") => {
            let id = req.param("id").unwrap_or("");
            let installed = Installed::load(paths, id)?;
            let verify = engine.verify(id, gates)?;
            Ok(Response::json(
                200,
                &json!({
                    "id": id,
                    "installed": installed,
                    "verify": verify,
                    "state_revision": state_revision(paths),
                }),
            ))
        }
        ("GET", "/probe-smack") => Ok(Response::json(200, &builtin::smack_probe()?)),
        ("GET", "/logs") => {
            let source = req.param("source").unwrap_or("");
            if source.is_empty()
                || !source
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Ok(Response::error(400, "invalid log source"));
            }
            let lines: usize = req
                .param("lines")
                .and_then(|s| s.parse().ok())
                .unwrap_or(200)
                .min(2000);
            let path = paths.logs().join(format!("{source}.log"));
            if !path.exists() {
                return Ok(Response::json(200, &json!({"source": source, "lines": []})));
            }
            let text = fs::read_to_string(&path)?;
            let tail: Vec<&str> = text.lines().rev().take(lines).collect::<Vec<_>>();
            let mut tail: Vec<&str> = tail.into_iter().rev().collect();
            tail.dedup_by(|a, b| a.is_empty() && b.is_empty());
            Ok(Response::json(200, &json!({"source": source, "lines": tail})))
        }
        ("POST", "/logs/dump") => {
            #[derive(serde::Deserialize)]
            struct Body {
                #[serde(default)]
                redacted: bool,
            }
            let body = req.json::<Body>().unwrap_or(Body { redacted: true });
            let _ = body.redacted;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            let out = paths
                .root
                .join("support")
                .join(format!("scourge-support-{stamp}.tar.gz"));
            let report = scourge_core::support::write(paths, &out)?;
            Ok(Response::json(
                200,
                &json!({
                    "ok": true,
                    "path": report.path.display().to_string(),
                    "bytes": report.bytes,
                    "sha256": report.sha256,
                    "entries": report.entries.len(),
                    "redactions": report.redactions,
                }),
            ))
        }
        ("GET", "/") => Ok(Response::text(
            200,
            "SCOURGE package manager. Try /health, /packages, /plan, /jobs.\n",
        )),
        _ => Ok(Response::error(404, "no such endpoint")),
    }
}

fn open_web_bundle(path: &str) -> Result<Bundle> {
    if path.is_empty() {
        bail!("bundle path is required");
    }
    let canonical = Path::new(path)
        .canonicalize()
        .with_context(|| format!("bundle path does not exist: {path}"))?;
    let allowed = ["/media/", "/run/media/", "/mnt/", "/rw_data/", "/tmp/"];
    let text = canonical.to_string_lossy();
    if !allowed.iter().any(|p| text.starts_with(p)) {
        bail!("bundle path is outside the local import roots");
    }
    Bundle::open(&canonical)
}

pub fn exit_code(result: Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        Err(e) => {
            if let Some(refusal) = guard::refusal_of(&e) {
                // Stable codes for the two self-protection refusals, with the
                // repair command on its own line so a script can act on it.
                eprintln!("ERROR[{}]: {e:#}", refusal.code());
                eprintln!("repair: {}", guard::REPAIR_COMMAND);
                return refusal.exit_code();
            }
            if let Some(refusal) = manager::refusal_of(&e) {
                eprintln!("ERROR[{}]: {e:#}", refusal.code);
                return refusal.exit;
            }
            eprintln!("ERROR: {e:#}");
            1
        }
    }
}

pub fn receipt_path(paths: &Paths, id: &str) -> PathBuf {
    paths.receipts().join(id)
}

pub fn last_receipt(paths: &Paths) -> Result<Option<Receipt>> {
    let path = paths.receipts().join("last.json");
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}

pub fn ensure_owner_only(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// Re-render the loopback-only ruleset and re-audit the live listener table.
/// Called at boot and after every commit. A failure is recorded and logged,
/// never fatal: the transaction that triggered it has already committed and
/// docs/28 keeps the residual visible instead of rolling back a good install.
fn netpolicy_refresh(paths: &Paths) {
    match scourge_core::netpolicy::refresh(paths) {
        Ok(report) => {
            if !report.ruleset_applied {
                eprintln!("netpolicy: ruleset not applied ({})", report.apply_detail);
            }
            for violation in &report.violations {
                eprintln!("netpolicy: {}", violation.detail);
            }
        }
        Err(error) => eprintln!("netpolicy: refresh failed: {error:#}"),
    }
}

pub fn version_line() -> String {
    format!("scourge-pkg {}", scourge_core::PLATFORM_VERSION)
}

pub fn util_version() -> String {
    util::now_epoch().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use scourge_core::gates::{Limits, SmackGate};
    use scourge_core::manifest::Bundle;
    use scourge_core::state::UiSeen;
    use scourge_core::transaction::{build_plan_with, Plan};
    use serde_json::Value;
    use std::collections::HashMap;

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

    fn test_root(prefix: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "scourge-jobs-{prefix}-{}-{}",
            std::process::id(),
            util::now_epoch()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn test_paths(root: &Path) -> Paths {
        let paths = Paths {
            root: root.join("rw_data/scourge"),
            fs_root: root.to_path_buf(),
        };
        paths.ensure_dirs().unwrap();
        write_vehicle(&paths, r#"{"gear":"P","known":true,"age_ms":0}"#);
        paths
    }

    fn write_vehicle(paths: &Paths, text: &str) {
        fs::create_dir_all(&paths.root).unwrap();
        fs::write(scourge_core::vehicle::vehicle_path(paths), text).unwrap();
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

    fn test_bundle(root: &Path, id: &str) -> PathBuf {
        test_bundle_with(root, id, |_| {})
    }

    /// Same bundle, with the caller free to change the manifest before it is
    /// written (scope, relations, services, ...).
    fn test_bundle_with(root: &Path, id: &str, mutate: impl FnOnce(&mut Value)) -> PathBuf {
        let dir = root.join(format!("bundle-{id}"));
        fs::create_dir_all(dir.join("payload")).unwrap();
        let data = format!("{id}-bytes");
        fs::write(dir.join("payload/f"), &data).unwrap();
        let hash = util::sha256_bytes(data.as_bytes());
        let mut manifest = json!({
            "schema": 2,
            "id": id,
            "version": "1.0.0",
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
                "destination": format!("/app/share/scourge/packages/{id}/f"),
                "sha256": hash,
                "size": data.len(),
                "prior": {"kind": "absent"}
            }]
        });
        mutate(&mut manifest);
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        dir
    }

    fn plan_for(root: &Path, paths: &Paths, gates: &Gates, id: &str) -> (Plan, PathBuf) {
        let dir = test_bundle(root, id);
        let bundle = Bundle::open(&dir).unwrap();
        let installed = Installed::load(paths, id).unwrap();
        let plan = build_plan_with(&bundle, gates, paths, installed.as_ref(), "unsigned", None).unwrap();
        (plan, dir)
    }

    fn acceptance(plan: &Plan) -> Vec<String> {
        scourge_core::warnings::acceptance_values(&plan.warnings)
    }

    /// The consent the CLI/HTTP surface would build for a full acceptance: the
    /// paired record plus every accepted ID (an uncoded hard warning is only
    /// an ID).
    fn full_consent(plan: &Plan) -> Consent {
        let mut consent =
            scourge_core::warnings::consent_for(&plan.warnings, &acceptance(plan), true).unwrap();
        consent.plan_id = plan.plan_id.clone();
        consent.consent_fp = plan.consent_fp.clone();
        consent
    }

    fn job_for(plan: &Plan, bundle: &Path, id: &str) -> Job {
        let consent = full_consent(plan);
        Job::new(
            id.to_string(),
            bundle.to_string_lossy().to_string(),
            true,
            &plan.plan_id,
            &plan.plan_sha256,
            &plan.consent_fp,
            &consent.accepted_warnings,
            &consent.accepted_warning_ids,
            true,
            "unsigned",
        )
    }

    fn request(method: &str, path: &str, body: Option<Value>) -> Request {
        Request {
            method: method.into(),
            path: path.into(),
            query: HashMap::new(),
            headers: HashMap::new(),
            body: body
                .map(|value| serde_json::to_vec(&value).unwrap())
                .unwrap_or_default(),
        }
    }

    /// A complete migration fixture for the HTTP surface: a legacy Battery
    /// install, a schema-2 catalog and one schema-2 bundle.
    fn migrate_fixture(root: &Path, paths: &Paths) -> (String, String) {
        let host_qml = "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml";
        let restore = "/rw_data/battery/backup/latest/Advanced.qml";
        let write = |path: &str, data: &[u8], mode: u32| {
            let host = root.join(path.trim_start_matches('/'));
            fs::create_dir_all(host.parent().unwrap()).unwrap();
            fs::write(&host, data).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&host, fs::Permissions::from_mode(mode)).unwrap();
        };
        write(host_qml, b"patched-advanced-qml\n", 0o644);
        write(restore, b"restored-advanced-qml\n", 0o644);
        write("/rw_data/battery/battery_daemon", b"legacy-daemon", 0o755);
        write("/etc/systemd/system/battery-daemon.service", b"legacy-unit", 0o644);
        let catalog = root.join("legacy_catalog.json");
        let document = json!({
            "schema": 2,
            "packages": [{
                "legacy_id": "battery.legacy",
                "package": "battery",
                "lineage": "scourge.legacy.battery",
                "inventory_path": "/rw_data/battery",
                "service": "",
                "service_probe": null,
                "sets": [{
                    "set_id": "s2-b16a",
                    "set_source": format!("owner-asset:{}", "a".repeat(64)),
                    "capture_status": "captured",
                    "files": [{
                        "path": "/rw_data/battery/battery_daemon",
                        "sha256": util::sha256_bytes(b"legacy-daemon"),
                        "size": 13,
                        "mode": 0o755,
                    }],
                    "external_files": [],
                    "owner_links": [],
                    "owner_data": ["/rw_data/battery"],
                    "accounts": [],
                }],
                "host_variants": [{
                    "patched_sha256": util::sha256_bytes(b"patched-advanced-qml\n"),
                    "restore_sha256": util::sha256_bytes(b"restored-advanced-qml\n"),
                    "restore_source": restore,
                    "size": 22,
                    "mode": 0o644,
                }],
                "restore_source": "/rw_data/battery/backup/latest",
                "migration": {},
                "provides": [],
            }],
        });
        let bytes = serde_json::to_vec_pretty(&document).unwrap();
        fs::write(&catalog, &bytes).unwrap();
        test_bundle(root, "battery");
        let marker = scourge_core::migrate::marker_path(paths, "battery").unwrap();
        assert!(!marker.exists());
        (
            catalog.to_string_lossy().to_string(),
            util::sha256_bytes(&bytes),
        )
    }

    fn migrate_body(catalog: &str, digest: &str, bundle: &Path) -> Value {
        json!({
            "legacy": "battery.legacy",
            "bundle": bundle.to_string_lossy(),
            "catalog": catalog,
            "catalog_sha256": digest,
            "allow_unsigned": true,
        })
    }

    #[test]
    fn migrate_dry_run_matches_the_planner_and_writes_nothing() {
        let root = test_root("migrate-dry");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (catalog, digest) = migrate_fixture(&root, &paths);
        let bundle = root.join("bundle-battery");
        let body = migrate_body(&catalog, &digest, &bundle);

        let response = handle_http_inner(&request("POST", "/migrate", Some(body.clone())), &paths, &gates)
            .unwrap();
        assert_eq!(response.status, 200);
        let document: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(document["status"], json!("planned"));
        assert_eq!(document["set_id"], json!("s2-b16a"));
        assert_eq!(document["catalog_sha256"], json!(digest));
        assert_eq!(document["variant"]["path"], json!(scourge_core::migrate::LEGACY_HOST_QML));
        assert!(document["warnings"].as_array().unwrap().len() >= 7);
        assert!(!document["consent_fp"].as_str().unwrap().is_empty());

        // The CLI and the HTTP surface both call the same planner, so the
        // consent document is the same one.
        let planned = scourge_core::migrate::plan(
            &paths,
            &gates,
            &MigrationRequest {
                legacy_id: "battery.legacy".into(),
                bundle: bundle.to_string_lossy().to_string(),
                catalog: catalog.clone(),
                catalog_sha256: digest.clone(),
                allow_unsigned: true,
                restore_source: None,
                restore_sha256: None,
                approve: false,
            },
        )
        .unwrap();
        assert_eq!(document["consent_fp"], json!(planned.consent_fp));
        assert_eq!(document["plan_sha256"], json!(planned.plan_sha256));
        assert_eq!(document["accept_required"], json!(acceptance(&planned)));
        // A dry run writes nothing.
        assert!(!scourge_core::migrate::marker_path(&paths, "battery").unwrap().exists());
        assert!(Installed::load(&paths, "battery").unwrap().is_none());
    }

    #[test]
    fn migrate_http_requires_every_warning_and_rejects_a_stale_plan() {
        let root = test_root("migrate-consent");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (catalog, digest) = migrate_fixture(&root, &paths);
        let bundle = root.join("bundle-battery");
        let body = migrate_body(&catalog, &digest, &bundle);

        let dry = handle_http_inner(&request("POST", "/migrate", Some(body.clone())), &paths, &gates)
            .unwrap();
        let document: Value = serde_json::from_slice(&dry.body).unwrap();
        let consent_fp = document["consent_fp"].as_str().unwrap().to_string();
        let plan_id = document["plan_id"].as_str().unwrap().to_string();

        // Missing consent: rejected with the warning that is missing.
        let mut approve = body.clone();
        approve["approve"] = json!(true);
        approve["plan_id"] = json!(plan_id);
        approve["consent_fp"] = json!(consent_fp);
        let response = handle_http_inner(&request("POST", "/migrate", Some(approve.clone())), &paths, &gates)
            .unwrap();
        assert_eq!(response.status, 403);
        let text = String::from_utf8_lossy(&response.body).to_string();
        assert!(text.contains("consent rejected"), "{text}");
        assert!(Installed::load(&paths, "battery").unwrap().is_none());

        // Every hard warning, the typed confirmation and a stale fingerprint:
        // the plan is refused before any write.
        let mut complete = approve.clone();
        complete["confirm_h1"] = json!(true);
        complete["accept_warnings"] = json!(document["accept_required"]);
        complete["consent_fp"] = json!("d".repeat(64));
        let response = handle_http(&request("POST", "/migrate", Some(complete.clone())), &paths, &gates);
        assert_eq!(response.status, 409);
        let text = String::from_utf8_lossy(&response.body).to_string();
        assert!(text.contains("stale_plan"), "{text}");
        assert!(!scourge_core::migrate::marker_path(&paths, "battery").unwrap().exists());

        // The current fingerprint applies and records the migration.
        complete["consent_fp"] = json!(consent_fp);
        let response = handle_http(&request("POST", "/migrate", Some(complete)), &paths, &gates);
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        let receipt: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(receipt["status"], json!("ok"));
        let installed = Installed::load(&paths, "battery").unwrap().unwrap();
        let record = installed.migration.as_ref().expect("the migration record");
        assert_eq!(record.legacy_id, "battery.legacy");
        assert_eq!(record.catalog_sha256, digest);
        assert_eq!(installed.replaced_receipts.len(), 1);
        assert!(scourge_core::migrate::marker_path(&paths, "battery").unwrap().exists());
        // A second migration of the same legacy install is refused.
        let error = scourge_core::migrate::plan(
            &paths,
            &gates,
            &MigrationRequest {
                legacy_id: "battery.legacy".into(),
                bundle: bundle.to_string_lossy().to_string(),
                catalog,
                catalog_sha256: digest,
                allow_unsigned: true,
                restore_source: None,
                restore_sha256: None,
                approve: false,
            },
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("already has a receipt"), "{error:#}");
    }

    /// The inverse over HTTP: the same dry-run document the CLI prints, the same
    /// consent rules, and one commit that puts the legacy install back.
    #[test]
    fn remove_of_a_migrated_package_is_the_ordered_inverse_over_http() {
        let _seam = NoSystemd::set();
        let root = test_root("remove-migrated-http");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (catalog, digest) = migrate_fixture(&root, &paths);
        let bundle = root.join("bundle-battery");
        let body = migrate_body(&catalog, &digest, &bundle);

        // Commit the migration first, through the same surface.
        let dry = handle_http_inner(&request("POST", "/migrate", Some(body.clone())), &paths, &gates)
            .unwrap();
        let document: Value = serde_json::from_slice(&dry.body).unwrap();
        let mut approve = body;
        approve["approve"] = json!(true);
        approve["plan_id"] = document["plan_id"].clone();
        approve["consent_fp"] = document["consent_fp"].clone();
        approve["confirm_h1"] = json!(true);
        approve["accept_warnings"] = document["accept_required"].clone();
        let response = handle_http(&request("POST", "/migrate", Some(approve)), &paths, &gates);
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        let marker = scourge_core::migrate::marker_path(&paths, "battery").unwrap();
        assert!(marker.exists());

        // The dry run is the consent document and writes nothing.
        let dry = handle_http_inner(
            &request("POST", "/remove", Some(json!({"id": "battery", "allow_unsigned": true}))),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(dry.status, 200);
        let document: Value = serde_json::from_slice(&dry.body).unwrap();
        assert_eq!(document["status"], json!("planned"));
        assert_eq!(document["migration_id"], json!("battery"));
        assert_eq!(document["legacy_id"], json!("battery.legacy"));
        assert_eq!(document["snapshot_sha256"].as_str().unwrap().len(), 64);
        assert!(!document["consent_fp"].as_str().unwrap().is_empty());
        assert!(Installed::load(&paths, "battery")
            .unwrap()
            .unwrap()
            .migration
            .is_some());

        // Every hard code is required, and a stale fingerprint is a 409.
        let mut approve = json!({"id": "battery", "approve": true, "allow_unsigned": true});
        let response = handle_http_inner(&request("POST", "/remove", Some(approve.clone())), &paths, &gates)
            .unwrap();
        assert_eq!(response.status, 403);
        let text = String::from_utf8_lossy(&response.body).to_string();
        assert!(text.contains("consent rejected"), "{text}");
        approve["confirm_h1"] = json!(true);
        approve["accept_warnings"] = document["accept_required"].clone();
        approve["plan_id"] = document["plan_id"].clone();
        approve["consent_fp"] = json!("d".repeat(64));
        let response = handle_http(&request("POST", "/remove", Some(approve.clone())), &paths, &gates);
        assert_eq!(response.status, 409);
        assert!(Installed::load(&paths, "battery")
            .unwrap()
            .unwrap()
            .migration
            .is_some());

        // Changed live content is stale content, not a bad request: the same
        // 409 stale_plan the fingerprint gets, before anything is written.
        let host_qml = root.join(scourge_core::migrate::LEGACY_HOST_QML.trim_start_matches('/'));
        let restored = fs::read(&host_qml).unwrap();
        fs::write(&host_qml, b"owner-edited-qml\n").unwrap();
        approve["consent_fp"] = document["consent_fp"].clone();
        let response = handle_http(
            &request("POST", "/remove", Some(approve.clone())),
            &paths,
            &gates,
        );
        assert_eq!(response.status, 409);
        let stale: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(stale["error"], json!("stale_plan"));
        assert!(
            stale["message"]
                .as_str()
                .unwrap()
                .contains("changed after the migration"),
            "{stale}"
        );
        assert!(Installed::load(&paths, "battery")
            .unwrap()
            .unwrap()
            .migration
            .is_some());
        fs::write(&host_qml, &restored).unwrap();

        // The current fingerprint runs the inverse.
        approve["consent_fp"] = document["consent_fp"].clone();
        let response = handle_http(&request("POST", "/remove", Some(approve)), &paths, &gates);
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        let receipt: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(receipt["status"], json!("ok"));
        assert_eq!(receipt["action"], json!("remove"));
        assert!(Installed::load(&paths, "battery").unwrap().is_none());
        let legacy = Installed::load(&paths, "battery.legacy")
            .unwrap()
            .expect("the legacy receipt is restored");
        assert_eq!(legacy.provenance, "legacy-adopted");
        assert!(!marker.exists());
        assert!(root
            .join("rw_data/battery/battery_daemon".trim_start_matches('/'))
            .exists());
        assert_eq!(
            fs::read(root.join(
                scourge_core::migrate::LEGACY_HOST_QML.trim_start_matches('/')
            ))
            .unwrap(),
            b"patched-advanced-qml\n"
        );
    }

    fn service_receipt(
        paths: &Paths,
        id: &str,
        unit: &str,
        runtime_control: bool,
    ) -> Installed {
        let destination = format!("/etc/systemd/system/{unit}");
        let body = format!("[Unit]\nDescription={id}\n");
        let host = paths.host(&destination).unwrap();
        fs::create_dir_all(host.parent().unwrap()).unwrap();
        fs::write(&host, &body).unwrap();
        let installed = Installed {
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
            files: vec![scourge_core::state::FileRecord {
                destination,
                sha256: util::sha256_bytes(body.as_bytes()),
                operation: String::new(),
                prior_sha256: None,
                backup: None,
            }],
            operations: Vec::new(),
            services: vec![unit.into()],
            service_specs: vec![scourge_core::manifest::ServiceSpec {
                unit: unit.into(),
                enable: false,
                start: None,
                runtime_control,
                listen: Vec::new(),
            }],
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
        };
        installed.save(paths).unwrap();
        installed
    }

    /// A fake `systemctl` that logs every call and flips one state file.
    fn fake_systemctl(root: &Path) -> PathBuf {
        let script = r#"#!/bin/sh
echo "$*" >> "__DIR__/calls.log"
case "$1" in
  is-active)
    state=$(cat "__DIR__/unit-state" 2>/dev/null || echo inactive)
    echo "$state"
    case "$state" in inactive|failed) exit 3;; *) exit 0;; esac
    ;;
  is-enabled) echo disabled; exit 1;;
  --no-block)
    case "$2" in
      start) echo active > "__DIR__/unit-state"; exit 0;;
      stop) echo inactive > "__DIR__/unit-state"; exit 0;;
    esac
    ;;
esac
exit 0
"#
        .replace("__DIR__", &root.to_string_lossy());
        let path = root.join("systemctl");
        fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn service_engine<'a>(paths: &'a Paths, root: &Path) -> Engine<'a> {
        let mut engine = Engine::for_test(paths);
        engine.no_systemd = false;
        engine.systemctl = fake_systemctl(root);
        engine
    }

    fn service_audit(paths: &Paths) -> Vec<String> {
        match fs::read_to_string(paths.audit().join("service.jsonl")) {
            Ok(text) => text.lines().map(str::to_string).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn error_body(response: &Response) -> Value {
        serde_json::from_slice(&response.body).unwrap()
    }

    #[test]
    fn service_route_success_and_idempotent_repeat() {
        let root = test_root("service-route");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let engine = service_engine(&paths, &root);

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "start", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 200);
        let value = error_body(&response);
        assert_eq!(value["ok"], true);
        assert_eq!(value["id"], "airplay");
        assert_eq!(value["unit"], "airplay-receiver.service");
        assert_eq!(value["action"], "start");
        assert_eq!(value["changed"], true);
        assert_eq!(value["active"], true);
        assert_eq!(value["enabled"], false);
        assert_eq!(value["parked"], true);
        assert!(value["updated"].as_u64().is_some());
        assert_eq!(value["state_revision"], 0);
        assert!(response
            .headers
            .iter()
            .any(|(name, _)| name == "X-SCOURGE-State-Revision"));

        let again = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "start", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(again.status, 200);
        assert_eq!(error_body(&again)["changed"], false);

        let stopped = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "stop", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(stopped.status, 200);
        assert_eq!(error_body(&stopped)["active"], false);
        assert_eq!(service_audit(&paths).len(), 3, "one line per audited call");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_rejects_bad_json_actions_and_missing_approval() {
        let root = test_root("service-route-shape");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let engine = service_engine(&paths, &root);

        let mut invalid = request("POST", "/service", None);
        invalid.body = b"not json".to_vec();
        let response = dispatch(&invalid, &paths, &gates, &engine);
        assert_eq!(response.status, 400);
        assert_eq!(error_body(&response)["error"], "bad_request");

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "restart", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 400);
        assert_eq!(error_body(&response)["error"], "bad_request");

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "start"})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 403);
        assert_eq!(error_body(&response)["error"], "approval_required");
        assert!(service_audit(&paths).is_empty(), "refusals before the receipt");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_unknown_package_is_404_and_unaudited() {
        let root = test_root("service-route-unknown");
        let paths = test_paths(&root);
        let gates = test_gates();
        let engine = service_engine(&paths, &root);

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "nope", "action": "start", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 404);
        assert_eq!(error_body(&response)["error"], "unknown_package");
        assert!(service_audit(&paths).is_empty());
        assert!(!paths
            .service_state_dir()
            .join("nope.json")
            .exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_denies_a_receipt_without_runtime_control() {
        let root = test_root("service-route-flag");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", false);
        let engine = service_engine(&paths, &root);

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "start", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 403);
        let value = error_body(&response);
        assert_eq!(value["error"], "runtime_control_denied");
        assert_eq!(value.as_object().unwrap().len(), 3);
        assert_eq!(service_audit(&paths).len(), 1);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_rejects_a_caller_supplied_unit() {
        let root = test_root("service-route-unit");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let engine = service_engine(&paths, &root);

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({
                    "id": "airplay", "action": "start", "approve": true,
                    "unit": "airplay-helper.service"
                })),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 403);
        assert_eq!(error_body(&response)["error"], "unit_mismatch");

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({
                    "id": "airplay", "action": "start", "approve": true,
                    "unit": "../../etc/passwd"
                })),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 400);
        assert_eq!(error_body(&response)["error"], "bad_request");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_route_reports_a_running_declared_unit_without_deleting() {
        let root = test_root("remove-route-running");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let state = paths.service_state_dir().join("airplay.json");
        fs::write(&state, b"{}").unwrap();
        fs::write(root.join("unit-state"), "active").unwrap();
        let engine = service_engine(&paths, &root);

        let response = dispatch(
            &request(
                "POST",
                "/remove",
                Some(json!({"id": "airplay", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 409);
        let value = error_body(&response);
        assert_eq!(value["error"], "unit_running");
        assert_eq!(value.as_object().unwrap().len(), 3);
        assert!(value["message"]
            .as_str()
            .unwrap()
            .contains("airplay-receiver.service"));
        assert!(response
            .headers
            .iter()
            .any(|(name, _)| name == "X-SCOURGE-State-Revision"));
        assert!(Installed::load(&paths, "airplay").unwrap().is_some());
        assert!(state.exists(), "the service record was deleted");
        let calls = fs::read_to_string(root.join("calls.log")).unwrap_or_default();
        assert!(!calls.contains("stop"), "a declared unit was stopped: {calls}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remove_route_reports_systemd_unavailable_without_deleting() {
        let root = test_root("remove-route-no-systemd");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let mut engine = service_engine(&paths, &root);
        engine.systemctl = root.join("missing-systemctl");

        let response = dispatch(
            &request(
                "POST",
                "/remove",
                Some(json!({"id": "airplay", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 503);
        let value = error_body(&response);
        assert_eq!(value["error"], "systemd_unavailable");
        assert_eq!(value.as_object().unwrap().len(), 3);
        assert!(Installed::load(&paths, "airplay").unwrap().is_some());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_origin_rejects_foreign_and_accepts_loopback_ports() {
        let root = test_root("service-route-origin");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let engine = service_engine(&paths, &root);
        let body = Some(json!({"id": "airplay", "action": "stop", "approve": true}));

        for origin in ["http://evil.example", "http://localhost.evil.com", "null"] {
            let mut cross = request("POST", "/service", body.clone());
            cross.headers.insert("origin".into(), origin.into());
            let response = dispatch(&cross, &paths, &gates, &engine);
            assert_eq!(response.status, 403, "{origin}");
            let value = error_body(&response);
            assert_eq!(value["error"], "cross_origin", "{origin}");
            assert_eq!(value.as_object().unwrap().len(), 3);
        }
        assert!(service_audit(&paths).is_empty(), "origin refuses before anything");

        for origin in [
            "http://127.0.0.1",
            "http://127.0.0.1:8094",
            "http://LOCALHOST:1",
            "http://[::1]",
            "http://[::1]:8094",
        ] {
            let mut allowed = request("POST", "/service", body.clone());
            allowed.headers.insert("origin".into(), origin.into());
            let response = dispatch(&allowed, &paths, &gates, &engine);
            assert_eq!(response.status, 200, "{origin}");
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn service_route_reports_a_pending_transaction_as_409_without_audit() {
        let root = test_root("service-route-pending");
        let paths = test_paths(&root);
        let gates = test_gates();
        service_receipt(&paths, "airplay", "airplay-receiver.service", true);
        let engine = service_engine(&paths, &root);
        let txn = paths.transactions().join("pending-1-1");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();

        let response = dispatch(
            &request(
                "POST",
                "/service",
                Some(json!({"id": "airplay", "action": "start", "approve": true})),
            ),
            &paths,
            &gates,
            &engine,
        );
        assert_eq!(response.status, 409);
        let value = error_body(&response);
        assert_eq!(value["error"], "transaction-pending");
        assert_eq!(value["repair"], guard::REPAIR_COMMAND);
        assert_eq!(value["exit_code"], 17);
        assert!(service_audit(&paths).is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn health_reports_pending_recovery_as_degraded() {
        let root = test_root("health-pending");
        let paths = test_paths(&root);
        let gates = test_gates();
        let txn = paths.transactions().join("pending-1-1");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let response = handle_http_inner(&request("GET", "/health", None), &paths, &gates)
            .unwrap();
        let value: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["pending_transaction"].as_str().is_some());
    }

    #[test]
    fn root_mode_config_is_gated_by_approval_and_park() {
        // Approving root mode reloads the broker; never let that reach the host.
        let _seam = NoSystemd::set();
        let root = test_root("root-config");
        let paths = test_paths(&root);
        let gates = test_gates();
        let body = json!({"package_mode": "root"});
        let response = handle_http_inner(&request("POST", "/config", Some(body)), &paths, &gates)
            .unwrap();
        assert_eq!(response.status, 403);

        let body = json!({
            "package_mode": "root", "approve": true,
            "confirm_root": true, "reauth": "owner"
        });
        write_vehicle(&paths, r#"{"gear":"D","known":true,"age_ms":0}"#);
        let err = handle_http_inner(&request("POST", "/config", Some(body.clone())), &paths, &gates)
            .unwrap_err();
        assert!(scourge_core::vehicle::is_park_refusal(&err), "{err:#}");

        write_vehicle(&paths, r#"{"gear":"P","known":true,"age_ms":0}"#);
        let response = handle_http_inner(&request("POST", "/config", Some(body)), &paths, &gates)
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(Config::load(&paths).unwrap().package_mode, "root");
    }

    #[test]
    fn contribution_registry_api_is_read_only_and_header_consistent() {
        let root = test_root("registry-api");
        let paths = test_paths(&root);
        let gates = test_gates();
        let mut request = request("GET", "/ui/contributions", None);
        request.query.insert("host".into(), "tweaks".into());
        let missing = handle_http_inner(&request, &paths, &gates).unwrap();
        assert_eq!(missing.status, 404);

        let document = br#"{"contract":"ui.contributions@1","schema":1,"host":"tweaks","state_revision":"7","descriptors":[]}"#;
        let path = paths.registry_path("tweaks");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, document).unwrap();
        let before = fs::read(&path).unwrap();
        for _ in 0..2 {
            let response = handle_http_inner(&request, &paths, &gates).unwrap();
            assert_eq!(response.status, 200);
            let value: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(value["state_revision"], "7");
            assert!(response.headers.iter().any(|(name, value)| {
                name == "X-SCOURGE-State-Revision" && value == "7"
            }));
            assert_eq!(fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn job_lifecycle_has_monotonic_completion_seq() {
        let root = test_root("lifecycle");
        let paths = test_paths(&root);
        let gates = test_gates();
        write_vehicle(&paths, r#"{"gear":"P","known":true,"age_ms":0}"#);
        let (plan_a, bundle_a) = plan_for(&root, &paths, &gates, "job-a");
        let job_a = job_for(&plan_a, &bundle_a, "job-test-a");
        job_a.save(&paths).unwrap();
        let done_a = run_job(&paths, &gates, "job-test-a").unwrap();
        assert_eq!(done_a.status, "ok");
        assert_eq!(done_a.completion_seq, 1);
        assert!(done_a.receipt_id.is_some());
        assert!(done_a.started_at.is_some() && done_a.finished_at.is_some());
        assert!(done_a.changed.iter().any(|p| p.ends_with("/f")));
        assert!(done_a.phases.iter().all(|p| p.status == "ok"));

        let (plan_b, bundle_b) = plan_for(&root, &paths, &gates, "job-b");
        let job_b = job_for(&plan_b, &bundle_b, "job-test-b");
        job_b.save(&paths).unwrap();
        let done_b = run_job(&paths, &gates, "job-test-b").unwrap();
        assert_eq!(done_b.status, "ok");
        assert_eq!(done_b.completion_seq, 2);
    }

    #[test]
    fn job_stale_consent_fails_closed() {
        let root = test_root("stale");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, bundle) = plan_for(&root, &paths, &gates, "job-stale");
        let job = job_for(&plan, &bundle, "job-test-stale");
        job.save(&paths).unwrap();
        paths.bump_registry_rev().unwrap();
        let done = run_job(&paths, &gates, "job-test-stale").unwrap();
        assert_eq!(done.status, "failed");
        assert!(done.error.as_deref().unwrap_or("").contains("stale plan"));
        assert!(done.receipt_id.is_none());
        assert_eq!(done.completion_seq, 1);
    }

    #[test]
    fn recovery_fails_ambiguous_running_jobs_but_accepts_committed_ones() {
        let root = test_root("recovery");
        let paths = test_paths(&root);
        let gates = test_gates();

        let (plan_a, bundle_a) = plan_for(&root, &paths, &gates, "recover-a");
        let mut ambiguous = job_for(&plan_a, &bundle_a, "job-recover-a");
        ambiguous.status = "running".into();
        ambiguous.started_at = Some(util::now_epoch());
        ambiguous.save(&paths).unwrap();
        let recovered = recover_jobs(&paths).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].status, "failed");
        assert!(recovered[0]
            .error
            .as_deref()
            .unwrap_or("")
            .contains("ambiguous"));
        assert!(!root
            .join("app/share/scourge/packages/recover-a/f")
            .exists());

        let (plan_b, bundle_b) = plan_for(&root, &paths, &gates, "recover-b");
        let job_b = job_for(&plan_b, &bundle_b, "job-recover-b");
        job_b.save(&paths).unwrap();
        let done = run_job(&paths, &gates, "job-recover-b").unwrap();
        assert_eq!(done.status, "ok");
        let mut interrupted = Job::load(&paths, "job-recover-b").unwrap().unwrap();
        interrupted.status = "running".into();
        interrupted.started_at = interrupted.receipt.as_ref().map(|r| r.finished_at);
        interrupted.completion_seq = 0;
        interrupted.save(&paths).unwrap();
        let recovered = recover_jobs(&paths).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].status, "ok");
        assert!(recovered[0].receipt_id.is_some());
        assert_eq!(recovered[0].completion_seq, 3);
    }

    #[test]
    fn cli_consent_resolves_codes_and_confirm_h1_is_boolean() {
        let root = test_root("consent-cli");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, _bundle) = plan_for(&root, &paths, &gates, "consent-cli");
        let coded = plan
            .warnings
            .iter()
            .find(|warning| warning.code == scourge_core::warnings::BUNDLE_UNSIGNED)
            .expect("unsigned H1")
            .clone();
        assert_eq!(
            plan.hard_warning_ids(),
            vec![coded.id.clone()],
            "fixture must have exactly one hard warning"
        );

        // `--confirm-h1` takes no value: a following token (even one that
        // reads like the boolean) is a usage refusal (exit 64), so a phrase
        // can never be mistaken for the typed confirmation.
        for value in ["yes", "true"] {
            let args = parse_args(vec![
                "apply".to_string(),
                "bundle".to_string(),
                "--confirm-h1".to_string(),
                value.to_string(),
            ])
            .unwrap();
            let error = consent_from_args(&args, &plan, false).unwrap_err();
            let refusal = manager::refusal_of(&error).expect("usage refusal");
            assert_eq!(refusal.exit, 64, "{value}");
            assert!(
                format!("{error:#}").contains("takes no value"),
                "{value}: {error:#}"
            );
        }
        // The `=` form is a value too: a bare flag is the only accepted form.
        for text in ["--confirm-h1=true", "--confirm-h1=yes"] {
            let args = parse_args(vec![
                "apply".to_string(),
                "bundle".to_string(),
                text.to_string(),
            ])
            .unwrap();
            let error = consent_from_args(&args, &plan, false).unwrap_err();
            let refusal = manager::refusal_of(&error).expect("usage refusal");
            assert_eq!(refusal.exit, 64, "{text}");
            assert!(
                format!("{error:#}").contains("takes no value"),
                "{text}: {error:#}"
            );
        }

        // The generated ID of a coded H1 is not its consent.
        let args = parse_args(vec![
            "apply".to_string(),
            "bundle".to_string(),
            "--accept-warning".to_string(),
            coded.id.clone(),
            "--confirm-h1".to_string(),
        ])
        .unwrap();
        let error = consent_from_args(&args, &plan, false).unwrap_err();
        assert!(format!("{error:#}").contains("accept the code"), "{error:#}");

        // The stable code plus the boolean records both fields.
        let args = parse_args(vec![
            "apply".to_string(),
            "bundle".to_string(),
            "--accept-warning".to_string(),
            coded.code.clone(),
            "--confirm-h1".to_string(),
        ])
        .unwrap();
        let consent = consent_from_args(&args, &plan, false).unwrap();
        assert_eq!(
            consent.accepted_warnings,
            vec![scourge_core::warnings::AcceptedWarning {
                code: coded.code.clone(),
                id: coded.id.clone(),
            }]
        );
        assert_eq!(consent.accepted_warning_ids, vec![coded.id.clone()]);
        plan.validate_consent(&consent, &paths).unwrap();

        // Confirmation alone is not consent.
        let args = parse_args(vec![
            "apply".to_string(),
            "bundle".to_string(),
            "--confirm-h1".to_string(),
        ])
        .unwrap();
        let consent = consent_from_args(&args, &plan, false).unwrap();
        assert!(consent.accepted_warnings.is_empty());
        assert!(plan.validate_consent(&consent, &paths).is_err());

        // A code this build knows but the plan does not carry is an unknown
        // code, and a duplicate code fails.
        let args = parse_args(vec![
            "apply".to_string(),
            "bundle".to_string(),
            "--accept-warning".to_string(),
            scourge_core::warnings::CATALOG_UNSIGNED.to_string(),
            "--confirm-h1".to_string(),
        ])
        .unwrap();
        let error = consent_from_args(&args, &plan, false).unwrap_err();
        assert!(
            format!("{error:#}").contains("unknown warning code"),
            "{error:#}"
        );
        let args = parse_args(vec![
            "apply".to_string(),
            "bundle".to_string(),
            "--accept-warning".to_string(),
            coded.code.clone(),
            "--accept-warning".to_string(),
            coded.code.clone(),
            "--confirm-h1".to_string(),
        ])
        .unwrap();
        let error = consent_from_args(&args, &plan, false).unwrap_err();
        assert!(format!("{error:#}").contains("more than once"), "{error:#}");
    }

    #[test]
    fn http_consent_takes_codes_and_status_exposes_installed_trust() {
        let root = test_root("http-codes");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, bundle) = plan_for(&root, &paths, &gates, "http-codes");
        let coded = plan
            .warnings
            .iter()
            .find(|warning| warning.code == scourge_core::warnings::BUNDLE_UNSIGNED)
            .expect("unsigned H1")
            .clone();
        let bundle_text = bundle.to_string_lossy().to_string();

        // An ID-only acceptance of a coded H1 is refused with the reason.
        let id_only = handle_http_inner(
            &request(
                "POST",
                "/jobs",
                Some(json!({
                    "bundle": bundle_text,
                    "plan_id": plan.plan_id,
                    "consent_fp": plan.consent_fp,
                    "accepted_warning_ids": plan.hard_warning_ids(),
                    "confirm_h1": true,
                    "allow_unsigned": true
                })),
            ),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(id_only.status, 403);
        let value: Value = serde_json::from_slice(&id_only.body).unwrap();
        assert!(
            value["error"]
                .as_str()
                .unwrap_or_default()
                .contains("accept the code"),
            "{value}"
        );

        // HTTP parity: `accept_warnings` carries the stable code and the job
        // records both the code and the resolved ID.
        let created = handle_http_inner(
            &request(
                "POST",
                "/jobs",
                Some(json!({
                    "bundle": bundle_text,
                    "plan_id": plan.plan_id,
                    "consent_fp": plan.consent_fp,
                    "accept_warnings": [coded.code.clone()],
                    "accepted_warning_ids": plan.hard_warning_ids(),
                    "confirm_h1": true,
                    "allow_unsigned": true
                })),
            ),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(created.status, 202);
        let created: Value = serde_json::from_slice(&created.body).unwrap();
        assert_eq!(created["job"]["accepted_warnings"][0]["code"], coded.code);
        assert_eq!(created["job"]["accepted_warnings"][0]["id"], coded.id);
        let job_id = created["job"]["id"].as_str().unwrap().to_string();

        let done = run_job(&paths, &gates, &job_id).unwrap();
        assert_eq!(done.status, "ok");
        let receipt = done.receipt.expect("receipt");
        assert_eq!(receipt.trust, "unsigned");
        assert_eq!(
            receipt.accepted_warnings,
            vec![scourge_core::warnings::AcceptedWarning {
                code: coded.code.clone(),
                id: coded.id.clone(),
            }]
        );

        // `.installed.trust` is where status reports it; there is no
        // top-level `trust` field.
        let mut status_request = request("GET", "/status", None);
        status_request.query.insert("id".into(), plan.id.clone());
        let status = handle_http_inner(&status_request, &paths, &gates).unwrap();
        assert_eq!(status.status, 200);
        let value: Value = serde_json::from_slice(&status.body).unwrap();
        assert_eq!(value["installed"]["trust"], "unsigned");
        assert!(value.get("trust").is_none(), "{value}");
    }

    /// An uncoded hard warning is accepted by ID alone, so that ID is part of
    /// the consent but not of the `(code, id)` pairs. It must still reach the
    /// receipt and the queued job record: deriving the ID list from the pairs
    /// alone made a detached apply revalidate a truncated consent and fail
    /// closed on a plan the owner had accepted.
    #[test]
    fn uncoded_hard_warning_ids_survive_the_receipt_and_a_detached_job() {
        let root = test_root("uncoded-ids");
        let paths = test_paths(&root);
        let gates = test_gates();
        // A system-scope app carries the code-less `scope-system` Hard warning
        // next to the coded `bundle.unsigned` H1.
        let dir = test_bundle_with(&root, "uncoded", |manifest| {
            manifest["scope"] = json!("system");
        });
        let bundle = Bundle::open(&dir).unwrap();
        let plan = build_plan_with(&bundle, &gates, &paths, None, "unsigned", None).unwrap();
        let coded = plan
            .warnings
            .iter()
            .find(|warning| warning.code == scourge_core::warnings::BUNDLE_UNSIGNED)
            .expect("unsigned H1")
            .clone();
        let uncoded = plan
            .warnings
            .iter()
            .find(|warning| warning.family == "scope-system")
            .expect("system-scope Hard warning")
            .clone();
        assert!(uncoded.code.is_empty());
        assert!(uncoded.severity.is_hard() && !uncoded.h1);
        let mut accepted_ids = vec![coded.id.clone(), uncoded.id.clone()];
        accepted_ids.sort();
        assert_eq!(plan.hard_warning_ids(), accepted_ids);

        let consent = full_consent(&plan);
        assert_eq!(
            consent.accepted_warnings,
            vec![scourge_core::warnings::AcceptedWarning {
                code: coded.code.clone(),
                id: coded.id.clone(),
            }],
            "only the coded warning has a pair"
        );
        assert_eq!(consent.accepted_warning_ids, accepted_ids);
        plan.validate_consent(&consent, &paths).unwrap();

        // A direct apply records both the pair and every accepted ID.
        let receipt = Engine::for_test(&paths)
            .apply_consented(&plan, &consent)
            .unwrap();
        assert_eq!(receipt.accepted_warnings, consent.accepted_warnings);
        assert_eq!(receipt.accepted_warning_ids, accepted_ids);

        // The detached job keeps the whole acceptance and revalidates against
        // it; a list derived from the pairs alone would fail here with
        // "must be accepted". Its own state root keeps the plan identical to
        // the one the job was accepted under.
        let job_root = test_root("uncoded-ids-job");
        let job_paths = test_paths(&job_root);
        let job_plan =
            build_plan_with(&bundle, &gates, &job_paths, None, "unsigned", None).unwrap();
        let job = job_for(&job_plan, &dir, "job-uncoded");
        assert_eq!(job.accepted_warnings, consent.accepted_warnings);
        assert_eq!(job.accepted_warning_ids, accepted_ids);
        job.save(&job_paths).unwrap();
        let done = run_job(&job_paths, &gates, "job-uncoded").unwrap();
        assert_eq!(done.status, "ok", "{:?}", done.error);
        let receipt = done.receipt.expect("receipt");
        assert_eq!(receipt.accepted_warnings, consent.accepted_warnings);
        assert_eq!(receipt.accepted_warning_ids, accepted_ids);
    }

    #[test]
    fn jobs_api_refuses_unparked_states() {
        let root = test_root("api-park");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, bundle) = plan_for(&root, &paths, &gates, "job-park");
        let body = json!({
            "bundle": bundle.to_string_lossy(),
            "plan_id": plan.plan_id,
            "consent_fp": plan.consent_fp,
            "accept_warnings": acceptance(&plan),
            "accepted_warning_ids": plan.hard_warning_ids(),
            "confirm_h1": true,
            "allow_unsigned": true
        });
        for (label, text) in [
            ("driving", Some(r#"{"gear":"D","known":true,"age_ms":0}"#)),
            ("unknown", Some(r#"{"gear":"P","known":false,"age_ms":0}"#)),
            ("malformed", Some("{not json")),
            ("stale", Some(r#"{"gear":"P","known":true,"age_ms":60000}"#)),
            ("missing", None),
        ] {
            match text {
                Some(text) => write_vehicle(&paths, text),
                None => {
                    let _ = fs::remove_file(scourge_core::vehicle::vehicle_path(&paths));
                }
            }
            let response = handle_http(
                &request("POST", "/jobs", Some(body.clone())),
                &paths,
                &gates,
            );
            assert_eq!(response.status, 403, "{label} was not refused");
            let value: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(value["error"], "not_parked", "{label}: {value}");
        }
        write_vehicle(&paths, r#"{"gear":"P","known":true,"age_ms":0}"#);
        let accepted = handle_http_inner(&request("POST", "/jobs", Some(body)), &paths, &gates)
            .unwrap();
        assert_eq!(accepted.status, 202);
    }

    #[test]
    fn jobs_api_status_codes_and_seen_seq() {
        let root = test_root("api");
        let paths = test_paths(&root);
        let gates = test_gates();
        write_vehicle(&paths, r#"{"gear":"P","known":true,"age_ms":0}"#);
        let (plan, bundle) = plan_for(&root, &paths, &gates, "job-api");
        let bundle_text = bundle.to_string_lossy().to_string();

        let missing = handle_http_inner(
            &request(
                "POST",
                "/jobs",
                Some(json!({"bundle": bundle_text, "accepted_warning_ids": [], "allow_unsigned": true})),
            ),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(missing.status, 400);

        let stale = handle_http_inner(
            &request(
                "POST",
                "/jobs",
                Some(json!({
                    "bundle": bundle_text,
                    "plan_id": plan.plan_id,
                    "consent_fp": "wrong",
                    "accepted_warning_ids": [],
                    "allow_unsigned": true
                })),
            ),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(stale.status, 409);

        let body = json!({
            "bundle": bundle_text,
            "plan_id": plan.plan_id,
            "consent_fp": plan.consent_fp,
            "accept_warnings": acceptance(&plan),
            "accepted_warning_ids": plan.hard_warning_ids(),
            "confirm_h1": true,
            "allow_unsigned": true
        });
        let created = handle_http_inner(
            &request("POST", "/jobs", Some(body.clone())),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(created.status, 202);
        let created_json: Value = serde_json::from_slice(&created.body).unwrap();
        let job_id = created_json["job"]["id"].as_str().unwrap().to_string();
        assert_eq!(created_json["job"]["plan_id"], plan.plan_id);
        assert_eq!(created_json["job"]["consent_fp"], plan.consent_fp);

        let active = handle_http_inner(&request("POST", "/jobs", Some(body)), &paths, &gates).unwrap();
        assert_eq!(active.status, 409);
        assert_eq!(
            serde_json::from_slice::<Value>(&active.body).unwrap()["error"],
            "job_active"
        );

        let list = handle_http_inner(&request("GET", "/jobs", None), &paths, &gates).unwrap();
        assert_eq!(list.status, 200);
        let job_get = handle_http_inner(
            &request("GET", &format!("/jobs/{job_id}"), None),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(job_get.status, 200);
        let missing_job =
            handle_http_inner(&request("GET", "/jobs/nope", None), &paths, &gates).unwrap();
        assert_eq!(missing_job.status, 404);

        let _done = run_job(&paths, &gates, &job_id).unwrap();
        let seen = handle_http_inner(
            &request("POST", "/ui/seen", Some(json!({"last_seen_seq": 99}))),
            &paths,
            &gates,
        )
        .unwrap();
        assert_eq!(seen.status, 200);
        assert_eq!(UiSeen::load(&paths).unwrap().last_seen_seq, 1);

        let vehicle = handle_http_inner(&request("GET", "/vehicle", None), &paths, &gates).unwrap();
        assert_eq!(vehicle.status, 200);
        let vehicle_json: Value = serde_json::from_slice(&vehicle.body).unwrap();
        assert_eq!(vehicle_json["known"], true);
        assert_eq!(vehicle_json["parked"], true);

        let last = handle_http_inner(&request("GET", "/receipts/last", None), &paths, &gates).unwrap();
        assert_eq!(last.status, 200);

        let mut cross = request("GET", "/health", None);
        cross.headers.insert("origin".into(), "http://evil.example".into());
        assert_eq!(handle_http(&cross, &paths, &gates).status, 403);
        let health = handle_http(&request("GET", "/health", None), &paths, &gates);
        assert!(health
            .headers
            .iter()
            .any(|(name, _)| name == "X-SCOURGE-State-Revision"));
    }

    #[test]
    fn http_logs_dump_writes_a_redacted_bundle() {
        let root = test_root("logs-dump");
        let paths = test_paths(&root);
        let gates = test_gates();
        let response = handle_http(
            &request("POST", "/logs/dump", Some(json!({"redacted": true}))),
            &paths,
            &gates,
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let value: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(value["ok"], true);
        let path = value["path"].as_str().expect("bundle path");
        assert!(Path::new(path).is_file(), "missing {path}");
        assert!(value["redactions"].as_u64().is_some());
    }

    #[test]
    fn netpolicy_serve_refuses_a_non_loopback_bind() {
        let root = test_root("netpolicy-bind");
        let paths = test_paths(&root);
        let args = parse_args(vec![
            "serve".to_string(),
            "--bind".to_string(),
            "0.0.0.0:8094".to_string(),
        ])
        .unwrap();
        let error = serve(&args, paths).unwrap_err().to_string();
        assert!(error.contains("0.0.0.0:8094"), "{error}");
        assert!(error.contains("loopback"), "{error}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn netpolicy_endpoint_reports_inventory_and_defaults_to_not_ok() {
        let root = test_root("netpolicy-endpoint");
        let paths = test_paths(&root);
        let value = netpolicy_json(&paths);
        assert_eq!(value["ok"], false);
        assert_eq!(value["table"], scourge_core::netpolicy::TABLE);
        let inventory = value["inventory"].as_array().unwrap();
        assert!(inventory
            .iter()
            .any(|entry| entry["unit"] == "scourged.service"
                && entry["address"] == "127.0.0.1"
                && entry["port"] == 8094));
        let exceptions = value["platform_exceptions"].as_array().unwrap();
        assert!(exceptions.iter().any(|entry| entry["port"] == 5353));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn netpolicy_refresh_writes_the_ruleset_and_audits_live_listeners() {
        let root = test_root("netpolicy-refresh");
        let paths = test_paths(&root);
        netpolicy_refresh(&paths);
        let ruleset = fs::read_to_string(scourge_core::netpolicy::ruleset_path(&paths)).unwrap();
        assert!(ruleset.contains("table inet scourge_net"), "{ruleset}");
        let report = scourge_core::netpolicy::load_report(&paths).unwrap();
        // The ruleset is written; the live audit result depends on the host.
        assert!(!report.ruleset_applied || report.apply_detail.contains("nft"));
        let value = netpolicy_json(&paths);
        assert_eq!(value["ruleset_applied"], report.ruleset_applied);
        fs::remove_dir_all(&root).ok();
    }

    fn guard_pending(paths: &Paths) -> String {
        let txn = "blocked-1-1";
        let dir = paths.transactions().join(txn);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("pending"), b"pending\n").unwrap();
        scourge_core::guard::begin_pending(paths, &dir, txn, "hash").unwrap();
        txn.to_string()
    }

    fn guard_marker(paths: &Paths) {
        let mut marker =
            scourge_core::guard::RecoveryMarker::begin(paths, Some("blocked-1-1".into())).unwrap();
        marker.fail(paths, "recovery backup missing").unwrap();
    }

    #[test]
    fn a_pending_transaction_refuses_every_http_mutation_with_409() {
        let root = test_root("guard-http");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, bundle) = plan_for(&root, &paths, &gates, "guard-http");
        guard_pending(&paths);
        let accept = json!({
            "bundle": bundle.to_string_lossy(),
            "plan_id": plan.plan_id,
            "consent_fp": plan.consent_fp,
            "accept_warnings": acceptance(&plan),
            "accepted_warning_ids": plan.hard_warning_ids(),
            "confirm_h1": true,
            "allow_unsigned": true
        });
        let apply_body = json!({
            "bundle": bundle.to_string_lossy(),
            "approve": true,
            "allow_unsigned": true,
            "plan_id": plan.plan_id,
            "consent_fp": plan.consent_fp,
            "accept_warnings": acceptance(&plan),
            "accepted_warning_ids": plan.hard_warning_ids(),
            "confirm_h1": true
        });
        let cases = vec![
            ("POST", "/jobs", Some(accept)),
            ("POST", "/apply", Some(apply_body)),
            ("POST", "/remove", Some(json!({"id": "demo", "approve": true}))),
            ("POST", "/layout/rebuild", None),
            ("POST", "/config", Some(json!({"package_mode": "permissioned", "approve": true}))),
        ];
        for (method, path, body) in cases {
            let response = handle_http(&request(method, path, body), &paths, &gates);
            let value: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(response.status, 409, "{method} {path}: {value}");
            assert_eq!(value["error"], "transaction-pending", "{path}: {value}");
            assert_eq!(value["repair"], "scourge-pkg recover", "{path}: {value}");
            assert_eq!(value["exit_code"], 17, "{path}: {value}");
        }
        // No job was accepted and nothing was installed.
        assert!(Job::list(&paths).unwrap().is_empty());
        assert!(Installed::load(&paths, "guard-http").unwrap().is_none());
    }

    #[test]
    fn a_failed_recovery_refuses_job_execution_and_keeps_the_job_queued() {
        let root = test_root("guard-exec");
        let paths = test_paths(&root);
        let gates = test_gates();
        let (plan, bundle) = plan_for(&root, &paths, &gates, "guard-exec");
        let job = job_for(&plan, &bundle, "job-guard-exec");
        job.save(&paths).unwrap();
        guard_marker(&paths);

        let blocked = run_job(&paths, &gates, "job-guard-exec").unwrap();
        assert_eq!(blocked.status, "pending", "a refusal must not fail the job");
        assert!(blocked.receipt_id.is_none());
        assert!(blocked
            .phases
            .iter()
            .any(|phase| phase.name == "load" && phase.detail.contains("recovery-required")));

        // The repair clears the marker; the same job then runs unchanged.
        scourge_core::guard::RecoveryMarker::clear(&paths).unwrap();
        let done = run_job(&paths, &gates, "job-guard-exec").unwrap();
        assert_eq!(done.status, "ok");
        assert!(done.receipt_id.is_some());
    }

    #[test]
    fn refusals_map_to_stable_exit_codes_and_name_the_repair() {
        use scourge_core::guard::{GuardError, Refusal};
        let pending: anyhow::Error =
            GuardError::new(Refusal::TransactionPending, "a pending transaction x").into();
        assert_eq!(exit_code(Err(pending)), 17);
        let recovery: anyhow::Error =
            GuardError::new(Refusal::RecoveryRequired, "recovery attempt 1 did not complete").into();
        assert_eq!(exit_code(Err(recovery)), 18);
        let other: anyhow::Error = anyhow::anyhow!("something else");
        assert_eq!(exit_code(Err(other)), 1);
        assert_eq!(exit_code(Ok(0)), 0);
    }

    /// The CLI accepts `--gates FILE`, so the regression test needs a valid
    /// table: one synthetic binary gate, firmware TEST (matches test_bundle).
    fn write_test_gates(root: &Path) -> PathBuf {
        let stock = b"0123456789ABCDEF";
        let document = json!({
            "schema": 1,
            "firmware": "TEST",
            "generated_by": "test",
            "binary_order": ["launcher"],
            "binaries": [{
                "kind": "launcher",
                "label": "Test",
                "path": "/app/bin/AppLauncher",
                "size": stock.len(),
                "stock_sha256": util::sha256_bytes(stock),
                "patched_sha256": util::sha256_bytes(b"patched-bytes"),
                "stub_hex": "31c0c3",
                "patches": []
            }],
            "smack_permissive": {
                "script": "/etc/smack_setup.sh",
                "flag": "/etc/smack_permissive",
                "flag_text": "flag\n",
                "stock_sha256": util::sha256_bytes(b"echo Privileged\n"),
                "provisioned": true,
                "replacements": [{
                    "label": "onlycap",
                    "old": "echo Privileged\n",
                    "new": "if [ -f /etc/smack_permissive ]; then printf '-' > /dev/null; fi\n"
                }]
            },
            "limits": {
                "max_payload_file_bytes": 1024,
                "max_total_backup_bytes": 4096,
                "free_space_margin_bytes": 0
            }
        });
        let path = root.join("gates.json");
        fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        path
    }

    #[test]
    fn apply_detached_is_refused_while_a_transaction_or_recovery_blocks() {
        // `run` reads its root from the environment; no other test in this
        // crate does, so a local lock is enough to keep it deterministic.
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let root = test_root("detached-guard");
        let paths = test_paths(&root);
        // The plan is built here only to learn the hard warning IDs the queue
        // must accept; the CLI rebuilds it from the same bundle and gates.
        let (plan, dir) = plan_for(&root, &paths, &test_gates(), "detached");
        let gates_path = write_test_gates(&root);
        std::env::set_var("SCOURGE_ROOT", &paths.root);
        std::env::set_var("SCOURGE_FS_ROOT", &root);
        let argv = || {
            let mut argv = vec![
                "apply-detached".to_string(),
                dir.to_string_lossy().to_string(),
                "--approve".to_string(),
                "--allow-unsigned".to_string(),
                "--confirm-h1".to_string(),
                "--gates".to_string(),
                gates_path.to_string_lossy().to_string(),
            ];
            for value in acceptance(&plan) {
                argv.push("--accept-warning".to_string());
                argv.push(value);
            }
            argv
        };

        // A pending transaction refuses the queue with exit 17.
        let txn = paths.transactions().join("demo-1");
        fs::create_dir_all(&txn).unwrap();
        scourge_core::guard::mark_pending(&paths, &txn, "demo-1", "hash").unwrap();
        let error = run(argv()).unwrap_err();
        assert_eq!(
            scourge_core::guard::refusal_of(&error),
            Some(scourge_core::guard::Refusal::TransactionPending),
            "{error:#}"
        );
        assert_eq!(exit_code(Err(error)), 17);
        assert!(Job::list(&paths).unwrap().is_empty(), "no job may be queued");

        // An unfinished recovery refuses the queue with exit 18.
        fs::remove_dir_all(&txn).unwrap();
        let mut marker = scourge_core::guard::RecoveryMarker::begin(&paths, None).unwrap();
        marker.fail(&paths, "backup missing").unwrap();
        let error = run(argv()).unwrap_err();
        assert_eq!(
            scourge_core::guard::refusal_of(&error),
            Some(scourge_core::guard::Refusal::RecoveryRequired),
            "{error:#}"
        );
        assert_eq!(exit_code(Err(error)), 18);
        assert!(Job::list(&paths).unwrap().is_empty(), "no job may be queued");

        // After the repair the same command queues exactly one job.
        scourge_core::guard::RecoveryMarker::clear(&paths).unwrap();
        assert_eq!(exit_code(run(argv())), 0);
        let jobs = Job::list(&paths).unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].status, "pending");

        std::env::remove_var("SCOURGE_ROOT");
        std::env::remove_var("SCOURGE_FS_ROOT");
    }

    // ---- WS1b: the control route over its mode-0600 Unix socket ----------
    //
    // Registration correctness, not authorization: these tests pin the wire
    // shape, the socket mode, the peer-uid evidence and the one-shot
    // capability. A forged request from a root package is a documented
    // non-goal (docs/26 §3), not a passing security test.

    fn control_receipt(paths: &Paths, package: &str, id: &str) {
        let descriptor: scourge_core::manifest::ContributionDescriptor =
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
                    "order": 10,
                    "default": true,
                    "apply": {"kind": "http", "service": "tweaks-core"}
                }]
            }))
            .unwrap();
        let receipt = Installed {
            id: package.into(),
            version: "1.0.0".into(),
            display_name: package.into(),
            manifest_sha256: format!("manifest-{package}"),
            provenance: "manager".into(),
            trust: scourge_core::state::TRUST_MANAGER.into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            installed_at: 0,
            files: Vec::new(),
            operations: Vec::new(),
            services: Vec::new(),
            service_specs: Vec::new(),
            data: Vec::new(),
            micom: Vec::new(),
            lineage: format!("scourge.{package}"),
            class: "mod".into(),
            scope: "package".into(),
            provides: Vec::new(),
            requires: Vec::new(),
            conflicts: Vec::new(),
            replaces: Vec::new(),
            ui_tiles: Vec::new(),
            ui_contributions: vec![descriptor],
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
        let revision = paths.bump_registry_rev().unwrap();
        scourge_core::registry::publish(paths, revision).unwrap();
    }

    fn control_socket_server(paths: Paths) -> PathBuf {
        let socket = paths.control_socket();
        let handler_paths = paths.clone();
        std::thread::spawn(move || {
            http::serve_unix(&socket.clone(), 0o600, move |req, uid| {
                handle_control(&req, uid, &handler_paths)
            })
            .unwrap();
        });
        let mut waits = 0;
        while !paths.control_socket().exists() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            waits += 1;
            assert!(waits < 250, "the control socket never appeared");
        }
        paths.control_socket()
    }

    fn control_call(
        socket: &Path,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixStream;
        let body = body
            .map(|value| serde_json::to_vec(&value).unwrap())
            .unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
        stream.flush().unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let text = String::from_utf8_lossy(&raw).to_string();
        let (head, body) = text.split_once("\r\n\r\n").expect("a complete response");
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .expect("a status line")
            .parse()
            .unwrap();
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    #[test]
    fn control_socket_is_0600_and_mints_then_redeems_over_the_wire() {
        use std::os::unix::fs::PermissionsExt;
        let root = test_root("control-socket");
        let paths = test_paths(&root);
        control_receipt(&paths, "a", "x");
        let revision = paths.registry_rev().unwrap().to_string();
        let socket = control_socket_server(paths.clone());

        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(&socket).unwrap();
        let mode = meta.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the control route must be 0600, got {mode:o}");
        let owner = meta.uid();

        let (status, health) = control_call(&socket, "GET", "/v1/health", None);
        assert_eq!(status, 200, "{health}");
        assert_eq!(health["scope"], "registration-correctness");
        assert_eq!(health["state_revision"], revision);
        assert_eq!(health["capability_ttl_seconds"], 30);

        // Unknown ids are refused at mint, with a stable code and the
        // SO_PEERCRED uid recorded as evidence rather than identity.
        let (status, denied) = control_call(
            &socket,
            "POST",
            "/v1/control",
            Some(json!({
                "host": "tweaks", "id": "nope", "value": true,
                "state_revision": revision, "core_rev": 4
            })),
        );
        assert_eq!(status, 403, "{denied}");
        assert_eq!(denied["error"], "unregistered");
        assert_eq!(denied["peer_uid"], json!(owner));
        assert_eq!(denied["peer_is_root"], json!(owner == 0));

        let (status, minted) = control_call(
            &socket,
            "POST",
            "/v1/control",
            Some(json!({
                "host": "tweaks", "id": "x", "value": false,
                "state_revision": revision, "core_rev": 4
            })),
        );
        assert_eq!(status, 200, "{minted}");
        assert_eq!(minted["ok"], true);
        assert_eq!(minted["capability"]["owner_package"], "a");
        assert_eq!(minted["capability"]["core_rev"], 4);
        assert_eq!(minted["capability"]["registry_generation"], revision);
        assert!(minted["capability"]["nonce"].as_str().unwrap().len() == 32);

        let capability = minted["capability"].clone();
        let (status, redeemed) = control_call(
            &socket,
            "POST",
            "/v1/control/redeem",
            Some(json!({
                "capability": capability, "value": false, "core_rev": 4
            })),
        );
        assert_eq!(status, 200, "{redeemed}");
        assert_eq!(redeemed["redemption"]["owner_package"], "a");
        assert_eq!(redeemed["redemption"]["intent_kind"], "value");

        // The same capability is single-use.
        let (status, replay) = control_call(
            &socket,
            "POST",
            "/v1/control/redeem",
            Some(json!({
                "capability": capability, "value": false, "core_rev": 4
            })),
        );
        assert_eq!(status, 409, "{replay}");
        assert_eq!(replay["error"], "replayed-nonce");

        let (status, _) = control_call(&socket, "GET", "/v1/control", None);
        assert_eq!(status, 404);
    }

    #[test]
    fn control_socket_relays_a_pending_transaction_refusal() {
        let root = test_root("control-pending");
        let paths = test_paths(&root);
        control_receipt(&paths, "a", "x");
        let revision = paths.registry_rev().unwrap().to_string();
        let socket = control_socket_server(paths.clone());

        let txn = paths.transactions().join("pending-9-9");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let (status, refused) = control_call(
            &socket,
            "POST",
            "/v1/control",
            Some(json!({
                "host": "tweaks", "id": "x", "value": true,
                "state_revision": revision, "core_rev": 1
            })),
        );
        assert_eq!(status, 409, "{refused}");
        assert_eq!(refused["error"], "transaction-pending");
        assert!(refused["repair"].as_str().unwrap().contains("recover"));
    }
}
