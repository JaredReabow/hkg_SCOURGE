// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Manager generations and the one selector (Phase 2 WS1a, first slice).
//!
//! A generation is a self-contained tree
//!
//! ```text
//! state/versions/<version>+<build>/{bin,systemd,share,manager.json}
//! state/versions/current -> <version>+<build>
//! ```
//!
//! and the image-baked factory tree is what the selector falls back to. A
//! switch is one `rename(2)` of that symlink, so binaries, `manager.json` and
//! the unit files inside a generation can never disagree, and no unit file is
//! rewritten by an install or a rollback: `scourge-launch` resolves the
//! selector at exec time.
//!
//! Deliberately absent from this slice: restarts, health polling, boot
//! counters, journal replay, signing. Nothing here calls `systemctl` or a
//! trust store; `signature: none` is recorded and anything else is refused.

use crate::state::Paths;
use crate::util::{atomic_write, ensure_parent, fsync_dir, fsync_tree, sha256_file};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

/// `manager.json` schema this manager reads. A newer schema is a stop.
pub const SCHEMA: u32 = 1;
/// The only signature state a generation may declare: there is no trust store.
pub const SIGNATURE_NONE: &str = "none";
/// Name of the record inside every generation and in the factory tree.
pub const MANAGER_JSON: &str = "manager.json";
/// The selector's name inside `state/versions/`.
pub const CURRENT_LINK: &str = "current";
/// Release 1 keeps the unit set fixed: a candidate may ship a subset of the
/// reserved names, never a change. The recovery units are image-fixed in
/// practice (they exec the factory path), but they are part of the set the
/// release installs, so a record that lists them is not a unit change.
pub const FIXED_UNITS: &[&str] = &[
    "scourged.service",
    "scourge-logd.service",
    "scourge-manager-healthcheck.service",
    "scourge-manager-rollback.service",
    "scourge-micomd.service",
    "scourge-recover.service",
    "scourge-term.service",
];
/// Reserved manager units, both directions (WS0 §2). A generation's `units`
/// list must be a subset of these; anything else is a unit change.
pub const RESERVED_UNITS: &[&str] = &[
    "scourged.service",
    "scourge-logd.service",
    "scourge-manager-healthcheck.service",
    "scourge-manager-rollback.service",
    "scourge-manager.target",
    "scourge-micomd.service",
    "scourge-recover.service",
    "scourge-term.service",
    "scourge-bootstrap.service",
];
/// Roles a generation may pin. A candidate that introduces a new role is
/// refused: the fixed units exec exactly these names.
pub const MANAGER_ROLES: &[&str] = &[
    "scourged",
    "scourge-pkg",
    "scourge-logd",
    "scourge-micomd",
    "scourge-recover",
    "scourge-term",
];
/// The factory tree also carries the selector itself.
pub const LAUNCHER: &str = "scourge-launch";
/// Roles the fixed units exec through the selector. A generation must pin
/// every one of them: a generation missing one cannot start its own unit, and
/// the launcher refuses a mixed tree instead of completing it from the factory.
pub const REQUIRED_ROLES: &[&str] = &["scourged", "scourge-term"];

/// Root entries the image-baked factory tree legitimately carries beside the
/// manager: the tooling the release stages there (`scripts/`, `netpolicy/`,
/// `update_gates.json`, `manifest.sha256`), a `generation/` candidate, and a
/// nested `factory/` tree. It is written once by the image build, never by a
/// switch.
pub const FACTORY_ENTRIES: &[&str] = &[
    "bin",
    "factory",
    "generation",
    "manager.json",
    "manifest.sha256",
    "netpolicy",
    "scripts",
    "share",
    "systemd",
    "update_gates.json",
];

/// What a generation may carry at its root. Anything else means the copy was
/// not produced by this manager.
const GENERATION_ENTRIES: &[&str] = &["bin", "manager.json", "share", "systemd"];

/// Which tree is being verified. The two shapes differ on purpose: a candidate
/// is untrusted input and gets the exact shape, while the image-baked factory
/// legitimately carries tooling beside the manager and its record may pin only
/// the binaries one release overlay staged into the shared directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKind {
    Generation,
    Factory,
}
/// Bounded switch history; two generations are the retention target (WS1b).
const HISTORY_LIMIT: usize = 32;

/// Exit code for a refused self-management request (spec: 18 = refused).
pub const EXIT_REFUSED: i32 = 18;
/// Exit code for a blocked self-management request (spec: 3 = blocked): the
/// request is well-formed but something the owner must clear is in the way.
pub const EXIT_BLOCKED: i32 = 3;
/// Exit code for a malformed `self` command line (spec: 64 = usage).
pub const EXIT_USAGE: i32 = 64;

/// A typed manager refusal, carried through `anyhow` so the CLI maps it to a
/// stable exit code without matching strings.
#[derive(Debug)]
pub struct SelectorError {
    pub code: &'static str,
    pub exit: i32,
    pub detail: String,
}

impl fmt::Display for SelectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for SelectorError {}

/// Refuse a self-management request (exit 18).
pub fn refused(code: &'static str, detail: impl Into<String>) -> anyhow::Error {
    SelectorError {
        code,
        exit: EXIT_REFUSED,
        detail: detail.into(),
    }
    .into()
}

/// Report a blocked self-management request (exit 3).
pub fn blocked(code: &'static str, detail: impl Into<String>) -> anyhow::Error {
    SelectorError {
        code,
        exit: EXIT_BLOCKED,
        detail: detail.into(),
    }
    .into()
}

/// Refuse a malformed `self` command line (exit 64).
pub fn usage(detail: impl Into<String>) -> anyhow::Error {
    SelectorError {
        code: "usage",
        exit: EXIT_USAGE,
        detail: detail.into(),
    }
    .into()
}

/// The typed refusal a failed call carries, if it was the selector that
/// refused it.
pub fn refusal_of(error: &anyhow::Error) -> Option<&SelectorError> {
    error.downcast_ref::<SelectorError>()
}

/// `manager.json`: the pins a generation is installed under.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagerRecord {
    #[serde(default)]
    pub schema: u32,
    pub version: String,
    pub commit: String,
    pub build_id: String,
    /// Binary name → sha256 of the exact bytes this generation ships.
    pub bins: BTreeMap<String, String>,
    #[serde(default)]
    pub units: Vec<String>,
    pub signature: String,
}

impl ManagerRecord {
    /// The generation id: what the selector points at and what a directory is
    /// named. `+` is the separator, so neither half may contain it.
    pub fn generation_id(&self) -> String {
        format!("{}+{}", self.version, self.build_id)
    }

    pub fn load(dir: &Path) -> Result<ManagerRecord> {
        let path = dir.join(MANAGER_JSON);
        let meta = fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                refused("record-missing", format!("{} has no {MANAGER_JSON}", dir.display()))
            } else {
                refused("record-unreadable", format!("cannot stat {}: {error}", path.display()))
            }
        })?;
        if !meta.file_type().is_file() {
            return Err(refused(
                "record-not-a-file",
                format!("{} is not a regular file", path.display()),
            ));
        }
        serde_json::from_slice(&fs::read(&path)?)
            .map_err(|error| refused("record-invalid", format!("{}: {error}", path.display())))
    }

    fn validate(&self, allow_launcher: bool) -> Result<()> {
        if self.schema > SCHEMA {
            return Err(refused(
                "schema-too-new",
                format!("manager.json schema {} is newer than {SCHEMA}", self.schema),
            ));
        }
        if self.schema != SCHEMA {
            return Err(refused(
                "schema-invalid",
                format!("manager.json schema {} is not {SCHEMA}", self.schema),
            ));
        }
        if self.signature != SIGNATURE_NONE {
            return Err(refused(
                "signature-unsupported",
                format!(
                    "signature {:?} is not accepted; release 1 records signature none and \
                     verifies pins, not authenticity",
                    self.signature
                ),
            ));
        }
        validate_id_part("version", &self.version)?;
        validate_id_part("build_id", &self.build_id)?;
        if self.commit.is_empty() {
            return Err(refused("record-invalid", "commit is empty"));
        }
        if self.bins.is_empty() {
            return Err(refused("record-invalid", "no binary pins"));
        }
        for (name, hash) in &self.bins {
            let known = MANAGER_ROLES.contains(&name.as_str())
                || (allow_launcher && name == LAUNCHER);
            if !known {
                return Err(refused(
                    "binary-unexpected",
                    format!("{name} is not a manager role this release runs"),
                ));
            }
            if !is_sha256_hex(hash) {
                return Err(refused(
                    "hash-missing",
                    format!("{name} has no valid sha256 pin ({hash:?})"),
                ));
            }
        }
        let mut seen: Vec<&str> = Vec::new();
        for unit in &self.units {
            if !RESERVED_UNITS.contains(&unit.as_str()) {
                return Err(refused(
                    "unit-unreserved",
                    format!("{unit} is not a reserved manager unit"),
                ));
            }
            if seen.contains(&unit.as_str()) {
                return Err(refused(
                    "unit-unreserved",
                    format!("{unit} is listed twice"),
                ));
            }
            seen.push(unit.as_str());
        }
        Ok(())
    }
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validate_id_part(field: &'static str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 64 {
        return Err(refused(
            "generation-invalid",
            format!("{field} must be 1..=64 characters"),
        ));
    }
    let ok = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !ok {
        return Err(refused(
            "generation-invalid",
            format!("{field} {value:?} must be [A-Za-z0-9._-] only"),
        ));
    }
    if value == "." || value == ".." {
        return Err(refused(
            "generation-invalid",
            format!("{field} must not be {value}"),
        ));
    }
    Ok(())
}

/// A generation id is `<version>+<build>`: one path component, no separators
/// beyond the `+` that joins the halves.
pub(crate) fn validate_generation_id(id: &str) -> Result<()> {
    if id.is_empty() || id.len() > 140 {
        return Err(refused(
            "generation-invalid",
            format!("generation id {id:?} must be 1..=140 characters"),
        ));
    }
    let ok = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if !ok || id.contains("..") || id.starts_with('.') {
        return Err(refused(
            "generation-invalid",
            format!("generation id {id:?} must be [A-Za-z0-9._+-] and not a dot path"),
        ));
    }
    Ok(())
}

/// Which tree the selector resolved to.
#[derive(Debug, Clone)]
pub enum Selection {
    /// A verified generation under `state/versions/`.
    Generation {
        id: String,
        dir: PathBuf,
        record: ManagerRecord,
    },
    /// The image-baked factory tree.
    Factory { dir: PathBuf },
}

impl Selection {
    pub fn dir(&self) -> &Path {
        match self {
            Selection::Generation { dir, .. } => dir,
            Selection::Factory { dir } => dir,
        }
    }

    pub fn generation_id(&self) -> Option<&str> {
        match self {
            Selection::Generation { id, .. } => Some(id),
            Selection::Factory { .. } => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Selection::Generation { .. } => "generation",
            Selection::Factory { .. } => "factory",
        }
    }
}

/// What the selector resolved to, and why it fell back when it did.
#[derive(Debug, Clone)]
pub struct Resolution {
    pub selection: Selection,
    pub factory: PathBuf,
    /// Present when `current` was missing or did not verify.
    pub fallback_reason: Option<String>,
}

/// The factory tree: `/app/share/scourge/factory` when it exists, else the
/// image-baked `/app/share/scourge` the current release installs into.
pub fn factory_root(paths: &Paths) -> PathBuf {
    let nested = paths.app_share().join("factory");
    if nested.join(MANAGER_JSON).is_file() || nested.join("bin").is_dir() {
        nested
    } else {
        paths.app_share()
    }
}

fn top_level_entries(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let entry = entry?;
        out.push(entry.file_name().to_string_lossy().into_owned());
    }
    out.sort();
    Ok(out)
}

/// Verify a generation tree against its own pins: every pinned binary exists,
/// is a regular executable file with the pinned sha256, nothing unpinned is
/// in `bin/`, and every unit it names is reserved.
pub fn verify_generation(dir: &Path) -> Result<ManagerRecord> {
    verify_tree(dir, TreeKind::Generation)
}

/// Verify the factory tree. `None` means the tree carries no record (the
/// released images do not yet), so it is trusted as image-baked.
pub fn verify_factory(dir: &Path) -> Result<Option<ManagerRecord>> {
    if !dir.is_dir() {
        return Err(refused(
            "factory-missing",
            format!("{} is not a directory", dir.display()),
        ));
    }
    if !dir.join(MANAGER_JSON).exists() {
        return Ok(None);
    }
    Ok(Some(verify_tree(dir, TreeKind::Factory)?))
}

fn verify_tree(dir: &Path, kind: TreeKind) -> Result<ManagerRecord> {
    let meta = fs::symlink_metadata(dir)
        .with_context(|| format!("cannot stat {}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(refused(
            "generation-invalid",
            format!("{} is not a plain directory", dir.display()),
        ));
    }
    let record = ManagerRecord::load(dir)?;
    record.validate(kind == TreeKind::Factory)?;
    let allowed = match kind {
        TreeKind::Generation => GENERATION_ENTRIES,
        TreeKind::Factory => FACTORY_ENTRIES,
    };
    for entry in top_level_entries(dir)? {
        // The factory also stages the image's documented `*.example` files
        // (micom.json.example and friends). A generation gets no such
        // latitude: its shape is exactly what this manager wrote.
        let example = kind == TreeKind::Factory && entry.ends_with(".example");
        if !example && !allowed.contains(&entry.as_str()) {
            return Err(refused(
                "generation-extra-entry",
                format!("{} carries an unexpected {entry}", dir.display()),
            ));
        }
    }
    if kind == TreeKind::Generation {
        for role in REQUIRED_ROLES {
            if !record.bins.contains_key(*role) {
                return Err(refused(
                    "role-not-pinned",
                    format!(
                        "the candidate does not pin {role}, which a fixed unit execs; a \
                         generation must carry every role its units start"
                    ),
                ));
            }
        }
    }
    let bin = dir.join("bin");
    for (name, pinned) in &record.bins {
        let path = bin.join(name);
        let meta = fs::symlink_metadata(&path).map_err(|_| {
            refused(
                "binary-missing",
                format!("{name} is pinned but missing at {}", path.display()),
            )
        })?;
        if !meta.file_type().is_file() {
            return Err(refused(
                "binary-not-regular",
                format!("{} is not a regular file", path.display()),
            ));
        }
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(refused(
                "binary-not-executable",
                format!("{} is not executable", path.display()),
            ));
        }
        let actual = sha256_file(&path)?;
        if &actual != pinned {
            return Err(refused(
                "hash-mismatch",
                format!("{name}: pinned {pinned}, found {actual}"),
            ));
        }
    }
    if kind == TreeKind::Generation {
        for entry in top_level_entries(&bin)? {
            if !record.bins.contains_key(&entry) {
                return Err(refused(
                    "binary-not-pinned",
                    format!("{} is not in manager.json", bin.join(&entry).display()),
                ));
            }
        }
    }
    Ok(record)
}

/// Why a `current` link cannot be used. Only [`read_current`] decides this;
/// [`resolve`] treats every such error as corruption and falls back.
fn read_link_id(paths: &Paths) -> Result<String> {
    let link = paths.manager_current();
    let meta = match fs::symlink_metadata(&link) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(refused("no-current", "no selector"))
        }
        Err(error) => {
            return Err(refused(
                "current-unreadable",
                format!("cannot stat {}: {error}", link.display()),
            ))
        }
    };
    if !meta.file_type().is_symlink() {
        return Err(refused(
            "current-not-symlink",
            format!("{} is not a symlink", link.display()),
        ));
    }
    let raw = fs::read_link(&link)
        .with_context(|| format!("cannot read {}", link.display()))?;
    let versions = paths.manager_versions();
    let target = if raw.is_absolute() {
        raw.clone()
    } else {
        versions.join(&raw)
    };
    for component in target.components() {
        if matches!(component, Component::ParentDir) {
            return Err(refused(
                "current-outside-versions",
                format!(
                    "{} → {} escapes the versions tree",
                    link.display(),
                    raw.display()
                ),
            ));
        }
    }
    if !target.starts_with(&versions) || target.parent() != Some(versions.as_path()) {
        return Err(refused(
            "current-outside-versions",
            format!(
                "{} → {} is outside {}",
                link.display(),
                raw.display(),
                versions.display()
            ),
        ));
    }
    let id = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    validate_generation_id(&id)?;
    Ok(id)
}

/// The generation id the selector names, with every escape route refused.
/// `Ok(None)` means there is no selector at all (factory is in use).
pub fn read_current(paths: &Paths) -> Result<Option<String>> {
    match read_link_id(paths) {
        Ok(id) => Ok(Some(id)),
        Err(error) => match refusal_of(&error) {
            Some(refusal) if refusal.code == "no-current" => Ok(None),
            _ => Err(error),
        },
    }
}

/// Resolve the selector: a verified generation, else the factory tree. A
/// missing or corrupt selector falls back; the factory record, when present,
/// must still verify (a failed pin is a stop, not a fallback).
pub fn resolve(paths: &Paths) -> Result<Resolution> {
    let factory = factory_root(paths);
    let rejected = match read_current(paths) {
        Ok(Some(id)) => {
            let dir = paths.manager_generation(&id);
            match verify_generation(&dir) {
                Ok(record) => {
                    return Ok(Resolution {
                        selection: Selection::Generation { id, dir, record },
                        factory,
                        fallback_reason: None,
                    })
                }
                Err(error) => Some(format!("generation {id} rejected: {error:#}")),
            }
        }
        Ok(None) => Some("no current selector".to_string()),
        Err(error) => Some(format!("{error:#}")),
    };
    verify_factory(&factory)?;
    Ok(Resolution {
        selection: Selection::Factory {
            dir: factory.clone(),
        },
        factory,
        fallback_reason: rejected,
    })
}

/// The binary a role runs, resolved from the selector. A generation that does
/// not pin the role is refused rather than completed from the factory tree:
/// mixing trees is what the single selector exists to prevent.
pub fn exec_target(resolution: &Resolution, role: &str) -> Result<PathBuf> {
    if !MANAGER_ROLES.contains(&role) {
        return Err(refused(
            "role-unknown",
            format!("{role} is not a manager role"),
        ));
    }
    if let Selection::Generation { record, .. } = &resolution.selection {
        if !record.bins.contains_key(role) {
            return Err(refused(
                "role-not-in-generation",
                format!(
                    "generation {} does not pin {role}; refusing a mixed tree",
                    record.generation_id()
                ),
            ));
        }
    }
    let path = resolution.selection.dir().join("bin").join(role);
    let meta = fs::symlink_metadata(&path)
        .map_err(|_| refused("binary-missing", format!("{} is absent", path.display())))?;
    if !meta.file_type().is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(refused(
            "binary-not-executable",
            format!("{} is not an executable file", path.display()),
        ));
    }
    Ok(path)
}

/// Replace this process with `target`: the exec side of `scourge-launch`.
/// Returns only on failure.
pub fn exec_replace(target: &Path, args: &[String]) -> Result<i32> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(target.as_os_str().as_bytes()).map_err(|_| {
        refused(
            "binary-missing",
            format!("{} contains a NUL byte", target.display()),
        )
    })?;
    let mut argv: Vec<CString> = Vec::with_capacity(args.len() + 1);
    argv.push(path.clone());
    for arg in args {
        argv.push(CString::new(arg.as_bytes()).map_err(|_| {
            refused("usage", format!("argument {arg:?} contains a NUL byte"))
        })?);
    }
    let mut pointers: Vec<*const libc::c_char> = argv.iter().map(|arg| arg.as_ptr()).collect();
    pointers.push(std::ptr::null());
    unsafe {
        libc::execv(path.as_ptr(), pointers.as_ptr());
    }
    Err(refused(
        "exec-failed",
        format!(
            "cannot exec {}: {}",
            target.display(),
            std::io::Error::last_os_error()
        ),
    ))
}

/// Switch the selector to `id` with one `rename(2)` of the symlink.
pub(crate) fn switch_current(paths: &Paths, id: &str) -> Result<()> {
    let versions = paths.manager_versions();
    ensure_parent(&paths.manager_current())?;
    let temp = versions.join(format!(
        ".current-{}-{}",
        std::process::id(),
        crate::util::now_epoch()
    ));
    let _ = fs::remove_file(&temp);
    std::os::unix::fs::symlink(id, &temp)
        .with_context(|| format!("cannot create {}", temp.display()))?;
    if let Err(error) = fs::rename(&temp, paths.manager_current()) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| {
            format!("cannot switch {} to {id}", paths.manager_current().display())
        });
    }
    fsync_dir(&versions)?;
    Ok(())
}

/// Remove the selector, so the image-baked factory tree runs again. The
/// unlink is followed by a directory fsync: a reverting boot must not see the
/// old target after a crash.
pub(crate) fn drop_current(paths: &Paths) -> Result<()> {
    let link = paths.manager_current();
    match fs::remove_file(&link) {
        Ok(()) => {
            fsync_dir(&paths.manager_versions())?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("cannot remove {}", link.display())),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct History {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    generations: Vec<String>,
}

fn load_history(paths: &Paths) -> History {
    fs::read(paths.manager_history())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<History>(&bytes).ok())
        .unwrap_or_default()
}

fn append_history(paths: &Paths, id: &str) -> Result<()> {
    let mut history = load_history(paths);
    history.schema = 1;
    history.generations.push(id.to_string());
    if history.generations.len() > HISTORY_LIMIT {
        let excess = history.generations.len() - HISTORY_LIMIT;
        history.generations.drain(..excess);
    }
    atomic_write(
        &paths.manager_history(),
        &serde_json::to_vec_pretty(&history)?,
        0o644,
        0,
        0,
        None,
    )
}

/// Append a switch to the history. The selector is already the truth at this
/// point, so a history write failure is reported and not turned into a failed
/// switch; rollback can still read the generations on disk.
fn record_switch(paths: &Paths, id: &str) {
    if let Err(error) = append_history(paths, id) {
        eprintln!("warning: {id} is selected but the switch history was not written: {error:#}");
    }
}

/// Generation ids present on disk, newest name first. Directory order is not
/// meaningful, so this is only a fallback for a lost history file.
fn generations_on_disk(paths: &Paths) -> Vec<String> {
    let mut out = Vec::new();
    let dir = paths.manager_versions();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == CURRENT_LINK || !entry.path().is_dir() {
                continue;
            }
            if validate_generation_id(&name).is_ok() {
                out.push(name);
            }
        }
    }
    out.sort();
    out.reverse();
    out
}

fn copy_tree(source: &Path, destination: &Path, executable: bool) -> Result<()> {
    fs::create_dir_all(destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;
    let mut entries: Vec<PathBuf> = fs::read_dir(source)
        .with_context(|| format!("cannot read {}", source.display()))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for from in entries {
        let name = from.file_name().unwrap_or_default();
        let to = destination.join(name);
        let meta = fs::symlink_metadata(&from)?;
        if meta.file_type().is_symlink() {
            return Err(refused(
                "candidate-symlink",
                format!("{} is a symlink", from.display()),
            ));
        }
        if meta.is_dir() {
            copy_tree(&from, &to, false)?;
        } else if meta.is_file() {
            fs::copy(&from, &to)
                .with_context(|| format!("cannot copy {} to {}", from.display(), to.display()))?;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(&to, fs::Permissions::from_mode(mode))
                .with_context(|| format!("cannot set mode on {}", to.display()))?;
        } else {
            return Err(refused(
                "candidate-special-file",
                format!("{} is not a regular file or directory", from.display()),
            ));
        }
    }
    Ok(())
}

fn unit_sets_equal(left: &[String], right: &[String]) -> bool {
    let mut a: Vec<&str> = left.iter().map(String::as_str).collect();
    let mut b: Vec<&str> = right.iter().map(String::as_str).collect();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

fn describe_units(units: &[String]) -> String {
    if units.is_empty() {
        "none".to_string()
    } else {
        let mut sorted: Vec<&str> = units.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        sorted.join(",")
    }
}

/// The unit set release 1 must keep: the verified current generation's, else
/// the factory baseline's, else [`FIXED_UNITS`].
fn baseline_units(paths: &Paths) -> Vec<String> {
    if let Ok(Some(id)) = read_current(paths) {
        if let Ok(record) = verify_generation(&paths.manager_generation(&id)) {
            return record.units;
        }
    }
    if let Ok(Some(record)) = verify_factory(&factory_root(paths)) {
        return record.units;
    }
    FIXED_UNITS.iter().map(|unit| unit.to_string()).collect()
}

#[derive(Debug, Clone)]
pub struct InstallOutcome {
    pub generation: String,
    pub previous: Option<String>,
    pub dir: PathBuf,
    pub bins: usize,
    pub units: Vec<String>,
}

/// Copy a hash-pinned candidate into `state/versions/<id>` and stop there: the
/// selector is not moved, so a fenced `self apply` can journal the rename
/// before it happens. Nothing is restarted and no unit file is touched.
pub(crate) fn publish(paths: &Paths, candidate: &Path) -> Result<InstallOutcome> {
    let meta = fs::symlink_metadata(candidate).map_err(|error| {
        refused(
            "candidate-missing",
            format!("cannot stat {}: {error}", candidate.display()),
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(refused(
            "candidate-invalid",
            format!("{} is not a plain directory", candidate.display()),
        ));
    }
    // The candidate must already carry the pins it is installed under; a tree
    // whose own hashes do not match is never copied anywhere.
    let record = verify_generation(candidate)?;
    let baseline = baseline_units(paths);
    if !unit_sets_equal(&record.units, &baseline) {
        return Err(refused(
            "units-changed",
            format!(
                "candidate units {{{}}} differ from the fixed set {{{}}}; release 1 keeps the \
                 units image-fixed and a switch never rewrites one",
                describe_units(&record.units),
                describe_units(&baseline)
            ),
        ));
    }
    for part in [&record.version, &record.build_id] {
        validate_id_part("generation", part)?;
    }
    let id = record.generation_id();
    validate_generation_id(&id)?;
    let previous = match read_current(paths) {
        Ok(current) => current,
        Err(error) => return Err(error),
    };
    if previous.as_deref() == Some(id.as_str()) {
        return Err(refused(
            "generation-exists",
            format!("{id} is already the selected generation"),
        ));
    }
    let target = paths.manager_generation(&id);
    // An unselected tree with this id is either a rollback target or the
    // leftover of a publish that crashed before the rename. Re-publishing the
    // same build id replaces it (the new copy is verified and fsynced before
    // the old tree is dropped), so an interrupted handoff stays retryable; the
    // *selected* generation is refused above and never touched.
    let leftover = target.exists();

    let versions = paths.manager_versions();
    fs::create_dir_all(&versions)
        .with_context(|| format!("cannot create {}", versions.display()))?;
    let stage = versions.join(format!(
        ".stage-{}-{}",
        std::process::id(),
        crate::util::now_epoch()
    ));
    let _ = fs::remove_dir_all(&stage);
    let staged = (|| -> Result<()> {
        fs::create_dir_all(&stage)?;
        copy_tree(&candidate.join("bin"), &stage.join("bin"), true)?;
        for optional in ["systemd", "share"] {
            let from = candidate.join(optional);
            if from.is_dir() {
                copy_tree(&from, &stage.join(optional), false)?;
            }
        }
        let mut canonical = serde_json::to_vec_pretty(&record)?;
        canonical.push(b'\n');
        atomic_write(&stage.join(MANAGER_JSON), &canonical, 0o644, 0, 0, None)?;
        // Re-verify what was actually written: the copy, not the source, is
        // what the selector will exec.
        verify_generation(&stage)?;
        // Every byte of the copy is on disk before the selector can name it,
        // and before an older tree under the same id is dropped.
        fsync_tree(&stage)?;
        if leftover {
            fs::remove_dir_all(&target)
                .with_context(|| format!("cannot replace {}", target.display()))?;
        }
        fs::rename(&stage, &target)
            .with_context(|| format!("cannot publish {}", target.display()))?;
        fsync_dir(&versions)?;
        Ok(())
    })();
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&stage);
        return Err(error);
    }
    Ok(InstallOutcome {
        generation: id,
        previous,
        dir: target,
        bins: record.bins.len(),
        units: record.units,
    })
}

/// Install a hash-pinned candidate as a new generation and point the selector
/// at it. No service is restarted and no unit file is touched: the running
/// manager keeps its own bytes until the owner restarts it.
pub fn install(paths: &Paths, candidate: &Path) -> Result<InstallOutcome> {
    let outcome = publish(paths, candidate)?;
    switch_current(paths, &outcome.generation)?;
    record_switch(paths, &outcome.generation);
    // The selection moved to a freshly verified tree: an older revert's reason
    // is history, not a block (DS1017). The selector already moved, so a
    // cleanup failure is reported, never turned into a failed install.
    if let Err(error) = crate::upgrade::clear_degraded_if_other(paths, Some(&outcome.generation)) {
        eprintln!(
            "warning: {} is selected but an older revert reason was not cleared: {error:#}",
            outcome.generation
        );
    }
    Ok(outcome)
}

#[derive(Debug, Clone)]
pub struct RollbackOutcome {
    pub from: String,
    pub to: String,
    pub dir: PathBuf,
}

/// Switch the selector back to the previous valid generation. History decides
/// the order; generations on disk are the fallback when the history file is
/// missing. Nothing is deleted and no unit is rewritten.
pub fn rollback(paths: &Paths) -> Result<RollbackOutcome> {
    let current = match read_current(paths)? {
        Some(id) => id,
        None => {
            return Err(refused(
                "already-factory",
                "the selector is factory; there is no previous generation to return to",
            ))
        }
    };
    let history = load_history(paths);
    let mut candidates: Vec<String> = Vec::new();
    for id in history.generations.iter().rev().chain(generations_on_disk(paths).iter()) {
        if id != &current && !candidates.contains(id) {
            candidates.push(id.clone());
        }
    }
    let mut rejections = Vec::new();
    for id in candidates {
        let dir = paths.manager_generation(&id);
        match verify_generation(&dir) {
            Ok(_) => {
                switch_current(paths, &id)?;
                record_switch(paths, &id);
                if let Err(error) = crate::upgrade::clear_degraded_if_other(paths, Some(&id)) {
                    eprintln!(
                        "warning: {id} is selected but an older revert reason was not cleared: \
                         {error:#}"
                    );
                }
                return Ok(RollbackOutcome {
                    from: current,
                    to: id,
                    dir,
                });
            }
            Err(error) => rejections.push(format!("{id}: {error:#}")),
        }
    }
    let detail = if rejections.is_empty() {
        format!("no generation besides {current} is installed")
    } else {
        format!(
            "no other generation verifies (current {current}): {}",
            rejections.join("; ")
        )
    };
    Err(refused("no-previous-generation", detail))
}

/// One generation as reported by `self status`.
#[derive(Debug, Clone, Serialize)]
pub struct GenerationView {
    pub id: String,
    pub dir: String,
    pub version: String,
    pub commit: String,
    pub build_id: String,
    pub units: Vec<String>,
    pub bins: BTreeMap<String, String>,
    pub signature: String,
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The factory baseline as reported by `self status`.
#[derive(Debug, Clone, Serialize)]
pub struct FactoryView {
    pub dir: String,
    pub pinned: bool,
    pub units: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub ok: bool,
    pub selection: &'static str,
    pub current: Option<GenerationView>,
    pub factory: FactoryView,
    pub generations: Vec<String>,
    pub history: Vec<String>,
    pub fixed_units: Vec<String>,
    /// Why a reverted handoff left the manager on the factory tree, if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded: Option<crate::upgrade::Degraded>,
    /// The handoff in flight, if one is fenced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal: Option<crate::upgrade::Journal>,
    pub fence: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

fn generation_view(paths: &Paths, id: &str) -> GenerationView {
    let dir = paths.manager_generation(id);
    match verify_generation(&dir) {
        Ok(record) => GenerationView {
            id: id.to_string(),
            dir: dir.display().to_string(),
            version: record.version,
            commit: record.commit,
            build_id: record.build_id,
            units: record.units,
            bins: record.bins,
            signature: record.signature,
            verified: true,
            error: None,
        },
        Err(error) => GenerationView {
            id: id.to_string(),
            dir: dir.display().to_string(),
            version: String::new(),
            commit: String::new(),
            build_id: String::new(),
            units: Vec::new(),
            bins: BTreeMap::new(),
            signature: String::new(),
            verified: false,
            error: Some(format!("{error:#}")),
        },
    }
}

/// Read-only report of the selector, the current generation and the factory.
/// Takes no lock: `self status` stays reachable while a fence or marker is
/// present (WS1a §6).
pub fn status(paths: &Paths) -> Status {
    let factory_dir = factory_root(paths);
    let (factory, factory_error) = match verify_factory(&factory_dir) {
        Ok(Some(record)) => (
            FactoryView {
                dir: factory_dir.display().to_string(),
                pinned: true,
                units: record.units,
                error: None,
            },
            None,
        ),
        Ok(None) => (
            FactoryView {
                dir: factory_dir.display().to_string(),
                pinned: false,
                units: Vec::new(),
                error: None,
            },
            None,
        ),
        Err(error) => (
            FactoryView {
                dir: factory_dir.display().to_string(),
                pinned: true,
                units: Vec::new(),
                error: Some(format!("{error:#}")),
            },
            Some(format!("{error:#}")),
        ),
    };
    let mut current = None;
    let mut fallback_reason = None;
    match read_current(paths) {
        Ok(Some(id)) => current = Some(generation_view(paths, &id)),
        Ok(None) => fallback_reason = Some("no current selector".to_string()),
        Err(error) => fallback_reason = Some(format!("{error:#}")),
    }
    let history = load_history(paths).generations;
    let mut generations: Vec<String> = history.iter().rev().cloned().collect();
    for id in generations_on_disk(paths) {
        if !generations.contains(&id) {
            generations.push(id);
        }
    }
    let current_verified = current.as_ref().map(|view| view.verified).unwrap_or(false);
    Status {
        ok: current_verified || (factory_error.is_none() && current.is_none()),
        selection: if current_verified { "generation" } else { "factory" },
        current,
        factory,
        generations,
        history,
        fixed_units: baseline_units_or_fixed(paths),
        degraded: crate::upgrade::load_degraded(paths),
        journal: crate::upgrade::load_journal(paths).ok().flatten(),
        fence: crate::upgrade::fence_held(paths),
        fallback_reason: if current_verified { None } else { fallback_reason },
    }
}

fn baseline_units_or_fixed(paths: &Paths) -> Vec<String> {
    let units = baseline_units(paths);
    if units.is_empty() {
        FIXED_UNITS.iter().map(|unit| unit.to_string()).collect()
    } else {
        units
    }
}

/// Make sure a generation directory is a generation and not something else.
/// Used by tests and by `self status --json` callers that want a hard answer.
pub fn require_generation(paths: &Paths, id: &str) -> Result<ManagerRecord> {
    validate_generation_id(id)?;
    let dir = paths.manager_generation(id);
    if !dir.exists() {
        bail!("no generation {id} at {}", dir.display());
    }
    verify_generation(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_ids_are_one_safe_component() {
        let record = ManagerRecord {
            schema: 1,
            version: "0.7.0".into(),
            commit: "dd82aa5".into(),
            build_id: "build-abc".into(),
            bins: BTreeMap::new(),
            units: Vec::new(),
            signature: SIGNATURE_NONE.into(),
        };
        assert_eq!(record.generation_id(), "0.7.0+build-abc");
        assert!(validate_generation_id(&record.generation_id()).is_ok());
        assert!(validate_generation_id("../etc").is_err());
        assert!(validate_generation_id("a/b").is_err());
        assert!(validate_id_part("version", "0.7.0/../x").is_err());
        assert!(validate_id_part("version", "0.7.0+x").is_err());
    }

    #[test]
    fn unit_comparison_ignores_order_but_not_membership() {
        let a = vec!["scourged.service".to_string(), "scourge-term.service".into()];
        let b = vec!["scourge-term.service".to_string(), "scourged.service".into()];
        assert!(unit_sets_equal(&a, &b));
        assert!(!unit_sets_equal(&a, &a[..1]));
    }
}
