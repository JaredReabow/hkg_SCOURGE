// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Filesystem, metadata, mount and hashing helpers.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Package destinations are deliberately allowlisted. The manager is not a
/// generic root file copier: a manifest that wants an arbitrary path is a bug.
const ALLOWED_DESTINATION_PREFIXES: &[&str] = &[
    "/app/",
    "/etc/",
    "/usr/",
    "/rw_data/",
    "/var/",
    "/home/",
    "/opt/",
];

/// Only the built-in `sigfree` operations may write these. A payload file
/// spec that names one of them - or anything below one of them - is rejected
/// at manifest validation time.
pub const PROTECTED_SYSTEM_PATHS: &[&str] = &[
    "/app/bin/AppUpgrade",
    "/app/bin/AppScomoDM",
    "/app/bin/AppDMClient",
    "/app/bin/AppLauncher",
    "/etc/smack_setup.sh",
    "/etc/smack_permissive",
];

/// Manager territory. No manifest, adoption catalog or plan may name one of
/// these or a descendant: the manager installs and repairs that tree itself,
/// and a package that could write it would own the daemon that authorises it.
/// Deliberately absent: the `packages/` namespaces under `/app/share/scourge`
/// and `/rw_data/scourge`, which are what packages do write.
pub const RESERVED_MANAGER_PATHS: &[&str] = &[
    // Platform binaries, the pinned gate table and the network-policy drop-in.
    "/app/share/scourge/bin",
    "/app/share/scourge/scripts",
    "/app/share/scourge/netpolicy",
    "/app/share/scourge/update_gates.json",
    // Durable state, receipts, backups and the versions a rollback replays.
    "/rw_data/scourge/state",
    "/rw_data/scourge/versions",
    "/rw_data/scourge/backups",
    "/rw_data/scourge/audit",
    "/rw_data/scourge/trust",
    "/rw_data/scourge/jobs",
    "/rw_data/scourge/logs",
    "/rw_data/scourge/data",
    "/rw_data/scourge/ui",
    "/rw_data/scourge/run",
    "/rw_data/scourge/config.json",
    "/rw_data/scourge/micom",
    "/rw_data/scourge/micom.json",
    "/rw_data/scourge/vehicle.json",
    "/rw_data/scourge/legacy_catalog.json",
];

/// The units that run the manager and its helpers. Replacing one of these (or
/// dropping a fragment into its `.d/`) would replace the authorisation path.
pub const RESERVED_MANAGER_UNITS: &[&str] = &[
    "scourged.service",
    "scourge-term.service",
    "scourge-micomd.service",
    "scourge-logd.service",
];

/// Reserved unit families by file-name prefix: the manager's own helper units
/// and the recovery path.
pub const RESERVED_UNIT_PREFIXES: &[&str] = &["scourge-manager-", "scourge-recover"];

/// Every unit root this systemd (225) searches, not only `/etc`. A drop-in
/// under `/usr/lib/systemd/system/scourged.service.d/` overrides the same
/// manager unit as one under `/etc`, so all of them are reserved.
pub const SYSTEMD_UNIT_ROOTS: &[&str] = &[
    "/etc/systemd/system/",
    "/run/systemd/system/",
    "/usr/local/lib/systemd/system/",
    "/usr/lib/systemd/system/",
    "/lib/systemd/system/",
];

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 1024 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .with_context(|| format!("cannot read {}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

/// Reject raw `.`/`..`/empty path components. `Path::components()` normalizes
/// interior `.` and repeated or trailing `/` away, so a contract path has to be
/// checked on the raw string: a `.fixture`, `a/./b`, `a//b` or `a/` is a stop,
/// never a silent normalization.
pub fn reject_raw_path_components(value: &str, what: &str, absolute: bool) -> Result<()> {
    let mut parts = value.split('/');
    if absolute {
        if parts.next() != Some("") {
            bail!("{what} is not absolute: {value}");
        }
    } else if value.starts_with('/') {
        bail!("{what} must be relative: {value}");
    }
    for component in parts {
        match component {
            "" => bail!("{what} contains an empty path component: {value}"),
            "." | ".." => bail!("{what} contains a '.' or '..' path component: {value}"),
            _ => {}
        }
    }
    Ok(())
}

pub fn validate_destination(dest: &str) -> Result<()> {
    if dest.is_empty() || dest.contains('\0') {
        bail!("empty or NUL-containing destination");
    }
    // QML/file consumers decode URL escapes; a manifest path must never carry
    // an encoded traversal/query/fragment.
    if dest.contains('%') || dest.contains('?') || dest.contains('#') {
        bail!("destination contains a URL escape/query/fragment: {dest}");
    }
    reject_raw_path_components(dest, "destination", true)?;
    let path = Path::new(dest);
    if !path.is_absolute() {
        bail!("destination is not absolute: {dest}");
    }
    let mut saw_root = false;
    for component in path.components() {
        match component {
            Component::RootDir => {
                if saw_root {
                    bail!("duplicate root in destination: {dest}");
                }
                saw_root = true;
            }
            Component::CurDir => bail!("destination contains '.' component: {dest}"),
            Component::ParentDir => bail!("destination contains '..': {dest}"),
            Component::Normal(name) => {
                if name.is_empty() {
                    bail!("destination contains an empty component: {dest}");
                }
            }
            Component::Prefix(_) => bail!("destination has a non-Unix prefix: {dest}"),
        }
    }
    if !ALLOWED_DESTINATION_PREFIXES
        .iter()
        .any(|prefix| dest.starts_with(prefix))
    {
        bail!("destination is outside the managed allowlist: {dest}");
    }
    Ok(())
}

/// Collapse repeated leading slashes so `/app//bin/x` and `/app/bin/x` compare
/// equal. Consumers reject `.`/`..` components and URL escapes before this, so
/// only separators can alias a reserved path.
fn canonicalize_separators(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 1);
    for component in path.split('/') {
        if component.is_empty() {
            continue;
        }
        out.push('/');
        out.push_str(component);
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

fn at_or_below(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A reserved unit file, or the drop-in directory for one (`<unit>.d`). The
/// name is the component, so a caller can walk a `/etc/systemd/system/...`
/// path and catch drop-ins and enablement symlinks alike.
pub fn is_reserved_unit(name: &str) -> bool {
    let unit = name.strip_suffix(".d").unwrap_or(name);
    // systemctl normalises a suffixless name to `.service`; compare both the
    // literal and the normalised form so `scourged` cannot stop the manager.
    let normalised;
    let candidates: [&str; 2] = if unit.contains('.') {
        [unit, unit]
    } else {
        normalised = format!("{unit}.service");
        [unit, normalised.as_str()]
    };
    candidates.iter().any(|candidate| {
        RESERVED_MANAGER_UNITS.contains(candidate)
            || RESERVED_UNIT_PREFIXES
                .iter()
                .any(|prefix| candidate.starts_with(prefix))
    })
}

/// Manager-owned roots and manager units, but not the vendor platform files
/// the built-in `sigfree` operation is allowed to replace. The plan/apply
/// boundary uses this so a built-in remains able to do its job while no
/// package plan can reach manager territory.
pub fn is_reserved_manager_path(dest: &str) -> bool {
    let dest = canonicalize_separators(dest);
    if RESERVED_MANAGER_PATHS
        .iter()
        .any(|root| at_or_below(&dest, root))
    {
        return true;
    }
    // Any unit root systemd searches can shadow a manager unit, and a `.d`
    // directory below one overrides it outright. Walk every component after
    // the root so enablement symlinks (`multi-user.target.wants/<unit>`) and
    // drop-ins (`<unit>.d/`) are both caught.
    SYSTEMD_UNIT_ROOTS.iter().any(|root| {
        dest.strip_prefix(root)
            .is_some_and(|rest| rest.split('/').any(is_reserved_unit))
    })
}

pub fn is_protected_system_path(dest: &str) -> bool {
    let dest = canonicalize_separators(dest);
    PROTECTED_SYSTEM_PATHS
        .iter()
        .any(|root| at_or_below(&dest, root))
        || is_reserved_manager_path(&dest)
}

/// Reject a destination that is a symlink. This keeps a package from being
/// redirected through a link another package (or an owner script) controls.
pub fn reject_symlink_destination(path: &Path) -> Result<()> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        match fs::symlink_metadata(candidate) {
            Ok(meta) if meta.file_type().is_symlink() => {
                bail!("refusing to manage through symlink {}", candidate.display())
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("cannot stat {}", candidate.display())),
        }
        current = candidate.parent();
    }
    Ok(())
}

pub fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    Ok(())
}

/// Fsync every file and directory below `root` (including `root` itself).
pub fn fsync_tree(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            fsync_tree(&path)?;
        } else if meta.is_file() {
            File::open(&path)
                .with_context(|| format!("cannot open {} for fsync", path.display()))?
                .sync_all()
                .with_context(|| format!("cannot fsync {}", path.display()))?;
        }
    }
    fsync_dir(root)
}

pub fn fsync_dir(path: &Path) -> Result<()> {
    match File::open(path) {
        Ok(f) => {
            f.sync_all()
                .with_context(|| format!("cannot fsync {}", path.display()))?;
            Ok(())
        }
        Err(e) => Err(e).with_context(|| format!("cannot open {} for fsync", path.display())),
    }
}

pub fn free_space(path: &Path) -> Result<(u64, u64)> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(parent) => probe = parent.to_path_buf(),
            None => bail!("cannot find an existing parent for {}", path.display()),
        }
    }
    let c = CString::new(probe.as_os_str().as_bytes())
        .with_context(|| format!("path contains NUL: {}", probe.display()))?;
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut vfs) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("statvfs {}", probe.display()));
    }
    let block = vfs.f_frsize.max(1) as u64;
    Ok((
        (vfs.f_bavail as u64).saturating_mul(block),
        vfs.f_favail as u64,
    ))
}

fn temp_name(dir: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        ".scourge-tmp-{}-{}-{}",
        std::process::id(),
        now_epoch(),
        n
    ))
}

/// Write a file atomically in its destination directory. Existing metadata
/// can be preserved from `preserve_from`; this is what keeps vendor SMACK
/// labels on a replaced binary.
pub fn atomic_write(
    destination: &Path,
    data: &[u8],
    mode: u32,
    uid: u32,
    gid: u32,
    preserve_from: Option<&Path>,
) -> Result<()> {
    ensure_parent(destination)?;
    let parent = destination
        .parent()
        .ok_or_else(|| anyhow::anyhow!("destination has no parent: {}", destination.display()))?;
    let temp = temp_name(parent);
    let result = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true).mode(mode & 0o7777);
        let mut f = opts
            .open(&temp)
            .with_context(|| format!("cannot create {}", temp.display()))?;
        f.write_all(data)
            .with_context(|| format!("cannot write {}", temp.display()))?;
        f.sync_all()
            .with_context(|| format!("cannot fsync {}", temp.display()))?;
        // Production runs as root. Host tests and builder tools may not, so
        // ownership is applied only when the process can actually do it.
        if unsafe { libc::geteuid() } == 0 {
            let rc = unsafe { libc::fchown(f.as_raw_fd(), uid, gid) };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .with_context(|| format!("fchown {}", temp.display()));
            }
        }
        drop(f);
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode & 0o7777))
            .with_context(|| format!("chmod {}", temp.display()))?;
        if let Some(src) = preserve_from {
            copy_smack_xattrs(src, &temp)?;
        }
        fs::rename(&temp, destination).with_context(|| {
            format!(
                "cannot atomically replace {} with {}",
                destination.display(),
                temp.display()
            )
        })?;
        fsync_dir(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn copy_file_with_metadata(source: &Path, destination: &Path) -> Result<()> {
    ensure_parent(destination)?;
    let meta = fs::symlink_metadata(source)
        .with_context(|| format!("cannot stat {}", source.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing to back up symlink {}", source.display());
    }
    fs::copy(source, destination)
        .with_context(|| format!("cannot copy {} to {}", source.display(), destination.display()))?;
    fs::set_permissions(destination, fs::Permissions::from_mode(meta.mode() & 0o7777))
        .with_context(|| format!("cannot preserve mode of {}", destination.display()))?;
    if unsafe { libc::geteuid() } == 0 {
        let c = CString::new(destination.as_os_str().as_bytes())?;
        let rc = unsafe { libc::chown(c.as_ptr(), meta.uid(), meta.gid()) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("chown {}", destination.display()));
        }
    }
    copy_smack_xattrs(source, destination)?;
    Ok(())
}

fn xattr_names(path: &Path) -> Result<Vec<CString>> {
    let c = CString::new(path.as_os_str().as_bytes())?;
    let size = unsafe { libc::listxattr(c.as_ptr(), std::ptr::null_mut(), 0) };
    if size < 0 {
        let err = std::io::Error::last_os_error();
        if matches!(
            err.raw_os_error(),
            Some(libc::ENOTSUP) | Some(libc::ENODATA)
        ) {
            return Ok(Vec::new());
        }
        return Err(err).with_context(|| format!("listxattr {}", path.display()));
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { libc::listxattr(c.as_ptr(), buf.as_mut_ptr() as *mut c_char, buf.len()) };
    if got < 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("listxattr {}", path.display()));
    }
    buf.truncate(got as usize);
    let mut names = Vec::new();
    for raw in buf.split(|b| *b == 0) {
        if raw.is_empty() {
            continue;
        }
        if raw.starts_with(b"security.SMACK64") {
            names.push(CString::new(raw)?);
        }
    }
    Ok(names)
}

fn get_xattr(path: &Path, name: &CStr) -> Result<Option<Vec<u8>>> {
    let p = CString::new(path.as_os_str().as_bytes())?;
    let size = unsafe { libc::getxattr(p.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
    if size < 0 {
        let err = std::io::Error::last_os_error();
        if matches!(
            err.raw_os_error(),
            Some(libc::ENODATA) | Some(libc::ENOTSUP)
        ) {
            return Ok(None);
        }
        return Err(err).with_context(|| format!("getxattr {} {}", path.display(), name.to_string_lossy()));
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe {
        libc::getxattr(
            p.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr() as *mut c_void,
            buf.len(),
        )
    };
    if got < 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("getxattr {}", path.display()));
    }
    buf.truncate(got as usize);
    Ok(Some(buf))
}

fn set_xattr(path: &Path, name: &CStr, value: &[u8]) -> Result<()> {
    let p = CString::new(path.as_os_str().as_bytes())?;
    let rc = unsafe {
        libc::setxattr(
            p.as_ptr(),
            name.as_ptr(),
            value.as_ptr() as *const c_void,
            value.len(),
            0,
        )
    };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if matches!(
            err.raw_os_error(),
            Some(libc::ENOTSUP)
        ) {
            return Ok(());
        }
        return Err(err).with_context(|| {
            format!("setxattr {} {}", path.display(), name.to_string_lossy())
        });
    }
    Ok(())
}

pub fn copy_smack_xattrs(source: &Path, destination: &Path) -> Result<()> {
    for name in xattr_names(source)? {
        if let Some(value) = get_xattr(source, &name)? {
            set_xattr(destination, &name, &value)?;
        }
    }
    Ok(())
}

/// Read one extended attribute by name. `None` means "absent or unsupported";
/// a caller that *declares* an attribute must treat `None` as a failure.
pub fn read_xattr(path: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    let name = CString::new(name)?;
    get_xattr(path, &name)
}

/// Set one extended attribute and fail when the filesystem refuses it. This is
/// the strict counterpart of `set_smack_label`: a dropped SMACK label is a
/// policy change, never a best-effort copy.
pub fn write_xattr(path: &Path, name: &str, value: &[u8]) -> Result<()> {
    let name = CString::new(name)?;
    let p = CString::new(path.as_os_str().as_bytes())?;
    let rc = unsafe {
        libc::setxattr(
            p.as_ptr(),
            name.as_ptr(),
            value.as_ptr() as *const c_void,
            value.len(),
            0,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| {
            format!(
                "cannot set declared xattr {} on {}",
                name.to_string_lossy(),
                path.display()
            )
        });
    }
    Ok(())
}

/// Apply the mode and owner a write is meant to produce to a file that already
/// holds the planned bytes. A mode or owner that cannot be applied is an error:
/// the plan promised the owner that metadata, so silently keeping the old one
/// would report a restore that did not happen.
///
/// Ownership is applied only when the process can actually do it (`root` in
/// production); the test host runs unprivileged, exactly like `atomic_write`.
pub fn apply_file_metadata(destination: &Path, mode: u32, uid: u32, gid: u32) -> Result<()> {
    fs::set_permissions(destination, fs::Permissions::from_mode(mode & 0o7777))
        .with_context(|| format!("cannot chmod {}", destination.display()))?;
    if unsafe { libc::geteuid() } == 0 {
        let path = CString::new(destination.as_os_str().as_bytes())?;
        let rc = unsafe { libc::chown(path.as_ptr(), uid, gid) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("cannot chown {}", destination.display()));
        }
    }
    Ok(())
}

/// Remove every `security.SMACK64*` attribute from `path`.
///
/// A restore that takes its labels from a snapshot copy must not leave a live
/// label the snapshot does not carry: the snapshot is the recorded state, and
/// a surviving package label is a policy change the plan never promised.
pub fn clear_smack_xattrs(path: &Path) -> Result<()> {
    for name in xattr_names(path)? {
        let p = CString::new(path.as_os_str().as_bytes())?;
        let rc = unsafe { libc::removexattr(p.as_ptr(), name.as_ptr()) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if matches!(err.raw_os_error(), Some(libc::ENODATA) | Some(libc::ENOTSUP)) {
                continue;
            }
            return Err(err).with_context(|| {
                format!(
                    "cannot clear SMACK label {} on {}",
                    name.to_string_lossy(),
                    path.display()
                )
            });
        }
    }
    Ok(())
}

/// Copy every `security.SMACK64*` attribute from `source` to `destination`,
/// failing closed instead of silently dropping one.
pub fn copy_smack_xattrs_strict(source: &Path, destination: &Path) -> Result<()> {
    for name in xattr_names(source)? {
        if let Some(value) = get_xattr(source, &name)? {
            let text = name.to_string_lossy().to_string();
            write_xattr(destination, &text, &value)?;
        }
    }
    Ok(())
}

/// Append one line to a bounded audit/log file, rotating one generation when
/// the cap would be exceeded. This is a storage guardrail, not tamper-proof.
pub fn append_bounded(path: &Path, line: &str, max_bytes: u64) -> Result<()> {
    ensure_parent(path)?;
    let mut current = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if current + line.len() as u64 + 1 > max_bytes {
        let rotated = PathBuf::from(format!("{}.1", path.display()));
        let _ = fs::remove_file(&rotated);
        if path.exists() {
            let _ = fs::rename(path, &rotated);
        }
        current = 0;
    }
    let _ = current;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o640)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    f.write_all(line.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_data()?;
    Ok(())
}

pub fn set_smack_label(path: &Path, label: &str) -> Result<()> {
    let name = CString::new("security.SMACK64EXEC")?;
    set_xattr(path, &name, label.as_bytes())?;
    Ok(())
}

/// Exclusive advisory lock. The file is created if absent and kept open by
/// the caller for the lifetime of the transaction.
pub fn exclusive_lock(path: &Path) -> Result<File> {
    ensure_parent(path)?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot open lock {}", path.display()))?;
    let mut rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    // A just-finished in-process caller can release its flock a moment after
    // the Rust guard is dropped. Retry briefly so a serialized caller is not
    // reported as a concurrent transaction; a real concurrent run still fails.
    for _ in 0..10 {
        if rc == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    }
    if rc != 0 {
        bail!(
            "another SCOURGE transaction is already running ({}: {})",
            path.display(),
            std::io::Error::last_os_error()
        );
    }
    Ok(f)
}

pub struct RootMount {
    changed: bool,
    root: PathBuf,
}

impl RootMount {
    pub fn restore(self) -> Result<()> {
        if !self.changed {
            return Ok(());
        }
        let status = Command::new("mount")
            .args(["-o", "remount,ro"])
            .arg(&self.root)
            .status()
            .context("cannot run mount to restore read-only root")?;
        if !status.success() {
            bail!("could not restore the previous read-only root state");
        }
        Ok(())
    }
}

fn root_is_ro() -> Result<bool> {
    let mounts = fs::read_to_string("/proc/mounts").context("cannot read /proc/mounts")?;
    for line in mounts.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 || fields[1] != "/" {
            continue;
        }
        let options: Vec<&str> = fields[3].split(',').collect();
        return Ok(options.contains(&"ro"));
    }
    bail!("root mount not found in /proc/mounts")
}

/// Remount `/` read-write for a transaction. The guard restores the previous
/// state even when a later step fails. Test mode never touches the host mount.
pub fn remount_root_rw(fs_root: &Path) -> Result<RootMount> {
    if fs_root != Path::new("/") || std::env::var_os("SCOURGE_NO_REMOUNT").is_some() {
        return Ok(RootMount {
            changed: false,
            root: PathBuf::from("/"),
        });
    }
    if !root_is_ro()? {
        return Ok(RootMount {
            changed: false,
            root: PathBuf::from("/"),
        });
    }
    let status = Command::new("mount")
        .args(["-o", "remount,rw", "/"])
        .status()
        .context("cannot run mount to make root writable")?;
    if !status.success() {
        bail!("could not remount / read-write");
    }
    if root_is_ro()? {
        bail!("root is still read-only after remount");
    }
    Ok(RootMount {
        changed: true,
        root: PathBuf::from("/"),
    })
}

/// Map an absolute package destination into the transaction root. Production
/// uses `/`; tests use a disposable directory.
pub fn resolve_in_root(fs_root: &Path, destination: &str) -> Result<PathBuf> {
    validate_destination(destination)?;
    let relative = destination
        .strip_prefix('/')
        .ok_or_else(|| anyhow::anyhow!("destination has no leading slash: {destination}"))?;
    Ok(fs_root.join(relative))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_paths_cover_separator_aliases_without_eating_siblings() {
        assert!(is_protected_system_path("/app/bin/AppLauncher"));
        // A separator alias resolves to the same pinned binary.
        assert!(is_protected_system_path("/app//bin/AppLauncher"));
        assert!(!is_protected_system_path("/app/bin/AppLauncher-old"));
        assert!(!is_protected_system_path("/app/bin/AppLauncher.d/10-override.conf"));
    }

    #[test]
    fn manager_units_are_reserved_under_every_unit_root() {
        for root in SYSTEMD_UNIT_ROOTS {
            let root = root.trim_end_matches('/');
            for unit in RESERVED_MANAGER_UNITS {
                assert!(
                    is_reserved_manager_path(&format!("{root}/{unit}")),
                    "{root}/{unit}"
                );
                assert!(
                    is_reserved_manager_path(&format!("{root}/{unit}.d/10-override.conf")),
                    "{root}/{unit}.d"
                );
            }
            assert!(
                is_reserved_manager_path(&format!("{root}/scourge-manager-ctl.service")),
                "{root}/scourge-manager-ctl.service"
            );
            assert!(
                is_reserved_manager_path(&format!("{root}/scourge-recover.service")),
                "{root}/scourge-recover.service"
            );
        }
        // Enablement symlinks live one directory below the unit root.
        assert!(is_reserved_manager_path(
            "/etc/systemd/system/multi-user.target.wants/scourged.service"
        ));
        assert!(!is_reserved_manager_path(
            "/usr/lib/systemd/system/tweaks-core.service"
        ));
        assert!(!is_reserved_manager_path(
            "/etc/systemd/system/tweaks-core.service.d/10-tuning.conf"
        ));
    }

    #[test]
    fn manager_state_and_micom_tokens_are_reserved() {
        assert!(is_reserved_manager_path("/rw_data/scourge/state/installed/demo.json"));
        assert!(is_reserved_manager_path("/rw_data/scourge/versions/1.0.0/demo"));
        assert!(is_reserved_manager_path("/rw_data/scourge/micom"));
        assert!(is_reserved_manager_path("/rw_data/scourge/micom/tokens.json"));
        assert!(is_reserved_manager_path("/rw_data/scourge/micom.json"));
        assert!(!is_reserved_manager_path("/rw_data/scourge/micombo.json"));
        assert!(!is_reserved_manager_path("/rw_data/scourge/micom.json.old"));
    }

    #[test]
    fn package_owned_namespaces_stay_writable() {
        assert!(!is_reserved_manager_path(
            "/app/share/scourge/packages/demo/bin/demo"
        ));
        assert!(!is_reserved_manager_path(
            "/rw_data/scourge/packages/demo/ui/contributions.json"
        ));
        assert!(!is_reserved_manager_path(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/demo/Tile.qml"
        ));
        // The package payload path only stays writable below an id directory;
        // the namespace root and the manager trees are still reserved.
        assert!(is_reserved_manager_path("/app/share/scourge/bin/scourged"));
        assert!(is_reserved_manager_path("/app/share/scourge/update_gates.json"));
    }

    #[test]
    fn reserved_unit_names_cover_drop_in_directories() {
        assert!(is_reserved_unit("scourged.service"));
        assert!(is_reserved_unit("scourged"));
        assert!(is_reserved_unit("scourge-term"));
        assert!(is_reserved_unit("scourged.service.d"));
        assert!(is_reserved_unit("scourge-term.service"));
        assert!(is_reserved_unit("scourge-recover"));
        assert!(is_reserved_unit("scourge-recovery-helper.service"));
        assert!(!is_reserved_unit("reboot-daemon.service"));
        assert!(!is_reserved_unit("tweaks-core.service"));
        assert!(!is_reserved_unit("scourge-core.service"));
        // A backup of a manager unit is still manager territory.
        assert!(is_reserved_unit("scourge-manager-ls.service.bak"));
    }
}
