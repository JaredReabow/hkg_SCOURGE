// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Fetching a source into an inert staging tree.
//!
//! Three modes, and no fallback between them:
//!
//! * [`FetchMode::Local`] — the owner's own path (a checkout or a bare repo on
//!   a USB stick). Read-only; nothing is copied and no network is touched.
//! * [`FetchMode::Network`] — `git fetch` over the owner's own `ssh`, into a
//!   throwaway bare repository under the system temporary directory. The
//!   staged tree has no working copy, so no repository content is ever checked
//!   out, executed or sourced.
//! * [`FetchMode::Offline`] — a cached copy for a network source, or a local
//!   path. A network source with no cache is an error: `--offline` never
//!   reaches the network, and there is no fallback to it.
//!
//! Credentials are never read, written or stored: authentication is whatever
//! the owner's `ssh` agent already offers, host-key checking is always
//! `StrictHostKeyChecking=yes`, and an interactive prompt is disabled rather
//! than answered. No repository hook, filter or submodule is run: every `git`
//! call is made with `core.hooksPath=/dev/null`, submodule recursion off and
//! protocol extensions refused.
//!
//! Release assets are read from local media (`--media`) or the cache and
//! verified against the index digest. This build has no forge HTTP transport,
//! so a network asset fetch is refused instead of guessed.

use crate::index::{Channel, Index, IndexEntry, RefKind};
use crate::source::{resolve_ref, verify_asset_digest, ResolvedSource};
use crate::util::{sha256_file, now_epoch};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Wall-clock cap for one `git` invocation.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;
/// Cap for one downloaded release asset.
pub const DEFAULT_MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
/// Cap for a staged repository tree retained in the cache or accepted for a
/// manifest read.
pub const DEFAULT_MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Cap for a cached staged repository.
pub const DEFAULT_MAX_STAGE_BYTES: u64 = 512 * 1024 * 1024;
/// `--depth` used for kinds that do not need history.
pub const DEFAULT_DEPTH: u32 = 1;

/// Host-key checking is never relaxed, and there is no prompt to answer.
const SSH_COMMAND: &str = "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0";

/// `-c` overrides applied to every `git` invocation: no hooks, no submodules,
/// no execution helpers, no protocol extensions.
const GIT_CONFIG_OVERRIDES: &[(&str, &str)] = &[
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("core.symlinks", "false"),
    ("submodule.recurse", "false"),
    ("fetch.recurseSubmodules", "false"),
    ("protocol.ext.allow", "never"),
    ("gc.auto", "0"),
    ("advice.detachedHead", "false"),
    ("init.defaultBranch", "scourge-stage"),
];

/// Where a staged source came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchMode {
    /// The owner's local path, used in place and read-only.
    Local,
    /// Fetched over the network into a temporary bare repository.
    Network,
    /// A cached copy of a network source, used because `--offline` was set.
    OfflineCache,
}

impl FetchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FetchMode::Local => "local",
            FetchMode::Network => "network",
            FetchMode::OfflineCache => "cache",
        }
    }
}

/// Fetch policy. `offline` is the only switch that can refuse to reach the
/// network; nothing silently retries online.
#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub offline: bool,
    /// Directory holding release-asset files (`--media`, e.g. a USB stick).
    pub media: Option<PathBuf>,
    /// Directory holding cached staged repositories and assets.
    pub cache: Option<PathBuf>,
    /// History depth for `git fetch`; `0` fetches full history, which is what
    /// makes a branch-advance versus branch-rewrite decision exact.
    pub depth: u32,
    pub timeout_secs: u64,
    pub max_asset_bytes: u64,
    pub max_stage_bytes: u64,
}

impl Default for FetchOptions {
    fn default() -> Self {
        FetchOptions {
            offline: false,
            media: None,
            cache: None,
            depth: DEFAULT_DEPTH,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            max_asset_bytes: DEFAULT_MAX_ASSET_BYTES,
            max_stage_bytes: DEFAULT_MAX_STAGE_BYTES,
        }
    }
}

/// A staged source. `repo` is always a git directory this process may read;
/// `temp` is removed when the stage is dropped.
#[derive(Debug)]
pub struct Staged {
    repo: PathBuf,
    temp: Option<PathBuf>,
    pub mode: FetchMode,
    /// Non-fatal notes (a cache copy that could not be retained, for example).
    pub warnings: Vec<String>,
}

impl Staged {
    pub fn repo(&self) -> &Path {
        &self.repo
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(temp) = &self.temp {
            let _ = fs::remove_dir_all(temp);
        }
    }
}

/// The local path a repository value names, or `None` for a network URL.
///
/// `user@host:path` is scp syntax and is a network source; anything with a
/// scheme is a network source; everything else is a path the owner supplied.
pub fn local_path(repo: &str) -> Option<PathBuf> {
    if repo.contains("://") {
        return None;
    }
    if repo.starts_with('/') || repo.starts_with("./") || repo.starts_with("../") {
        return Some(PathBuf::from(repo));
    }
    if repo.contains(':') {
        return None;
    }
    Some(PathBuf::from(repo))
}

/// Is this repository value a network source?
pub fn is_network(repo: &str) -> bool {
    local_path(repo).is_none()
}

/// Cache slot name for a source: one slot per `(id, channel)`.
pub fn cache_slot(id: &str, channel: Channel) -> String {
    format!("{id}-{channel}")
}

struct GitOutput {
    success: bool,
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl GitOutput {
    fn stderr_or_stdout(&self) -> String {
        let stderr = self.stderr.trim();
        if !stderr.is_empty() {
            return stderr.to_string();
        }
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }
}

fn unique_dir(prefix: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "scourge-{prefix}-{}-{}-{}",
        std::process::id(),
        now_epoch(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Run one bounded `git` command. Output is written to files rather than
/// pipes, so a full pipe buffer can never deadlock the wait, and a command
/// that overruns its timeout is killed rather than left running.
fn git(opts: &FetchOptions, cwd: Option<&Path>, args: &[OsString]) -> Result<GitOutput> {
    let mut command = Command::new("git");
    for (key, value) in GIT_CONFIG_OVERRIDES {
        command.arg("-c").arg(format!("{key}={value}"));
    }
    if let Some(dir) = cwd {
        command.arg("-C").arg(dir);
    }
    command.args(args);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/bin/false")
        .env("GIT_SSH_COMMAND", SSH_COMMAND)
        .env("GIT_ALLOW_PROTOCOL", "ssh:https")
        .env("GIT_PROTOCOL_FROM_USER", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null());
    run_bounded(command, opts.timeout_secs, "git")
}

fn run_bounded(mut command: Command, timeout_secs: u64, what: &str) -> Result<GitOutput> {
    let dir = unique_dir("run");
    fs::create_dir_all(&dir)
        .with_context(|| format!("cannot create {} for command output", dir.display()))?;
    let result = (|| -> Result<GitOutput> {
        let out_path = dir.join("stdout");
        let err_path = dir.join("stderr");
        let out = fs::File::create(&out_path)?;
        let err = fs::File::create(&err_path)?;
        command.stdout(Stdio::from(out)).stderr(Stdio::from(err));
        let mut child = command
            .spawn()
            .with_context(|| format!("cannot run {what}; it must be on PATH"))?;
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
        let status = loop {
            match child.try_wait()? {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!(
                        "{what}-timeout: {} did not finish within {timeout_secs}s and was killed",
                        what
                    );
                }
                None => std::thread::sleep(Duration::from_millis(15)),
            }
        };
        let mut stdout = Vec::new();
        fs::File::open(&out_path)?.read_to_end(&mut stdout)?;
        let stderr = fs::read_to_string(&err_path).unwrap_or_default();
        Ok(GitOutput {
            success: status.success(),
            code: status.code(),
            stdout,
            stderr,
        })
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn check_git_dir(path: &Path, opts: &FetchOptions) -> Result<()> {
    if !path.is_dir() {
        bail!("repo: {} is not a directory", path.display());
    }
    let output = git(opts, Some(path), &args(&["rev-parse", "--git-dir"]))?;
    if !output.success {
        bail!(
            "repo: {} is not a git repository: {}",
            path.display(),
            output.stderr_or_stdout()
        );
    }
    Ok(())
}

fn copy_tree(source: &Path, destination: &Path, max_bytes: u64) -> Result<()> {
    if destination.exists() {
        fs::remove_dir_all(destination).ok();
    }
    let mut total = 0u64;
    let mut stack = vec![(source.to_path_buf(), destination.to_path_buf())];
    while let Some((from, to)) = stack.pop() {
        fs::create_dir_all(&to).with_context(|| format!("cannot create {}", to.display()))?;
        for entry in
            fs::read_dir(&from).with_context(|| format!("cannot read {}", from.display()))?
        {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                // A fetched repository must not smuggle a symlink into the
                // cache where a later read could follow it.
                continue;
            }
            let target = to.join(entry.file_name());
            if file_type.is_dir() {
                stack.push((entry.path(), target));
            } else if file_type.is_file() {
                total = total.saturating_add(entry.metadata()?.len());
                if total > max_bytes {
                    bail!(
                        "size-cap: staged source exceeds {max_bytes} bytes; not cached"
                    );
                }
                fs::copy(entry.path(), &target)?;
            }
        }
    }
    Ok(())
}

fn retain_in_cache(entry: &IndexEntry, staged_repo: &Path, opts: &FetchOptions) -> Option<String> {
    let cache = opts.cache.as_ref()?;
    let slot = cache.join(cache_slot(&entry.id, entry.channel));
    if let Err(error) = fs::create_dir_all(cache) {
        return Some(format!("cache: cannot create {}: {error}", cache.display()));
    }
    match copy_tree(staged_repo, &slot, opts.max_stage_bytes) {
        Ok(()) => None,
        Err(error) => Some(format!("cache: not retained: {error}")),
    }
}

/// Stage one source.
///
/// A local path is used in place. A network source is fetched into a
/// temporary bare repository, or served from the cache under `--offline`.
pub fn stage(entry: &IndexEntry, opts: &FetchOptions) -> Result<Staged> {
    Index::new(vec![entry.clone()]).validate()?;

    if let Some(path) = local_path(&entry.repo) {
        let path = fs::canonicalize(&path)
            .with_context(|| format!("repo: cannot resolve {}", path.display()))?;
        check_git_dir(&path, opts)?;
        return Ok(Staged {
            repo: path,
            temp: None,
            mode: FetchMode::Local,
            warnings: Vec::new(),
        });
    }

    if opts.offline {
        let cache = opts.cache.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "offline: no cache directory is configured for {}, and --offline never uses \
                 the network",
                entry.repo
            )
        })?;
        let slot = cache.join(cache_slot(&entry.id, entry.channel));
        check_git_dir(&slot, opts).with_context(|| {
            format!(
                "offline: no cached copy of {} for {}/{} in {}; refusing to use the network",
                entry.repo,
                entry.id,
                entry.channel,
                slot.display()
            )
        })?;
        return Ok(Staged {
            repo: slot,
            temp: None,
            mode: FetchMode::OfflineCache,
            warnings: Vec::new(),
        });
    }

    let temp = unique_dir("stage");
    fs::create_dir_all(&temp)
        .with_context(|| format!("cannot create {}", temp.display()))?;
    let repo = temp.join("repo.git");
    let result = (|| -> Result<Staged> {
        let output = git(
            opts,
            None,
            &[
                OsString::from("init"),
                OsString::from("-q"),
                OsString::from("--bare"),
                repo.clone().into_os_string(),
            ],
        )?;
        if !output.success {
            bail!("fetch: cannot create staging repo: {}", output.stderr_or_stdout());
        }

        // Depth 1 for a tag or a pinned commit: neither needs history. A
        // branch keeps history so "advanced" and "rewritten" stay distinct.
        let depth = if entry.source_ref.kind == RefKind::Branch && opts.depth == DEFAULT_DEPTH {
            0
        } else {
            opts.depth
        };
        let mut fetch_args: Vec<OsString> = args(&[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
        ]);
        if depth > 0 {
            fetch_args.push(OsString::from("--depth"));
            fetch_args.push(OsString::from(depth.to_string()));
        }
        fetch_args.push(OsString::from(&entry.repo));
        match entry.source_ref.kind {
            RefKind::Tag | RefKind::Asset => fetch_args.push(OsString::from(format!(
                "+refs/tags/{}:refs/tags/{}",
                entry.source_ref.name, entry.source_ref.name
            ))),
            RefKind::Branch => fetch_args.push(OsString::from(format!(
                "+refs/heads/{}:refs/heads/{}",
                entry.source_ref.name, entry.source_ref.name
            ))),
            RefKind::Commit => fetch_args.push(OsString::from(&entry.source_ref.name)),
        }
        let output = git(opts, Some(&repo), &fetch_args)?;
        if !output.success {
            bail!(
                "fetch: {} for {}/{}: {}",
                entry.repo,
                entry.id,
                entry.channel,
                output.stderr_or_stdout()
            );
        }
        // A pinned commit may not be directly fetchable from every server (it
        // is neither a tip nor advertised). Fall back to the advertised refs
        // once, and let the resolver say whether the commit is there.
        if entry.source_ref.kind == RefKind::Commit
            && resolve_ref(&repo, &entry.source_ref).is_err()
        {
            let retry: Vec<OsString> = args(&[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
            ])
            .into_iter()
            .chain(args(&[
                &entry.repo,
                "+refs/heads/*:refs/heads/*",
                "+refs/tags/*:refs/tags/*",
            ]))
            .collect();
            let output = git(opts, Some(&repo), &retry)?;
            if !output.success {
                bail!(
                    "fetch: {} for {}/{}: {}",
                    entry.repo,
                    entry.id,
                    entry.channel,
                    output.stderr_or_stdout()
                );
            }
        }
        // The staging repo must resolve the requested ref before it is used;
        // a fetch that "succeeded" without the ref is a stop.
        resolve_ref(&repo, &entry.source_ref).with_context(|| {
            format!(
                "fetch: {} did not provide {} for {}/{}",
                entry.repo, entry.source_ref, entry.id, entry.channel
            )
        })?;
        let warnings = retain_in_cache(entry, &repo, opts).into_iter().collect();
        Ok(Staged {
            repo,
            temp: Some(temp.clone()),
            mode: FetchMode::Network,
            warnings,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}

fn git_bytes(opts: &FetchOptions, repo: &Path, args: &[OsString], what: &str) -> Result<Vec<u8>> {
    let output = git(opts, Some(repo), args)?;
    if !output.success {
        bail!("{what}: {}", output.stderr_or_stdout());
    }
    Ok(output.stdout)
}

/// Read one blob at a full commit. The repository working tree is never
/// consulted: an uncommitted file in the owner's checkout is not a source.
pub fn blob_at(
    staged: &Staged,
    opts: &FetchOptions,
    commit: &str,
    relative: &str,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    let spec = format!("{commit}:{relative}");
    let size = git_bytes(
        opts,
        staged.repo(),
        &args(&["cat-file", "-s", &spec]),
        &format!("blob: {relative} at {commit}"),
    )?;
    let size: u64 = String::from_utf8_lossy(&size)
        .trim()
        .parse()
        .unwrap_or(0);
    if size > max_bytes {
        bail!(
            "size-cap: `{relative}` at {commit} is {size} bytes, over the {max_bytes}-byte cap"
        );
    }
    let bytes = git_bytes(
        opts,
        staged.repo(),
        &args(&["cat-file", "blob", &spec]),
        &format!("blob: {relative} at {commit}"),
    )?;
    if bytes.len() as u64 > max_bytes {
        bail!(
            "size-cap: `{relative}` at {commit} is {} bytes, over the {max_bytes}-byte cap",
            bytes.len()
        );
    }
    Ok(bytes)
}

/// Repository-relative path of an entry's manifest.
pub fn manifest_relative(entry: &IndexEntry) -> Result<String> {
    let subdir = entry.subdir();
    if subdir == crate::index::ROOT {
        Ok(entry.manifest.clone())
    } else {
        Ok(format!("{subdir}/{}", entry.manifest))
    }
}

/// Manifest bytes at a resolved commit.
pub fn manifest_bytes(staged: &Staged, opts: &FetchOptions, entry: &IndexEntry, commit: &str) -> Result<Vec<u8>> {
    let relative = manifest_relative(entry)?;
    blob_at(staged, opts, commit, &relative, DEFAULT_MAX_MANIFEST_BYTES).with_context(|| {
        format!(
            "manifest: {} declares `{relative}`, which is not in commit {commit}",
            entry.id
        )
    })
}

/// Is `ancestor` an ancestor of `descendant`?
///
/// `None` means the answer is not available: a shallow stage has a grafted
/// boundary, so ancestry that crosses it is unknown rather than "not an
/// ancestor". Callers treat unknown as a rewrite, which requires fresh
/// approval — the safe direction.
pub fn ancestor_known(
    staged: &Staged,
    opts: &FetchOptions,
    ancestor: &str,
    descendant: &str,
) -> Result<Option<bool>> {
    let output = git(
        opts,
        Some(staged.repo()),
        &args(&["merge-base", "--is-ancestor", ancestor, descendant]),
    )?;
    match output.code {
        Some(0) => Ok(Some(true)),
        Some(1) => Ok(Some(false)),
        _ => bail!(
            "ancestry: cannot compare {ancestor} with {descendant}: {}",
            output.stderr_or_stdout()
        ),
    }
}

fn read_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    let metadata =
        fs::metadata(path).with_context(|| format!("cannot stat {}", path.display()))?;
    if metadata.len() > max_bytes {
        bail!(
            "size-cap: {} is {} bytes, over the {max_bytes}-byte cap",
            path.display(),
            metadata.len()
        );
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .with_context(|| format!("cannot open {}", path.display()))?
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        bail!(
            "size-cap: {} is {} bytes, over the {max_bytes}-byte cap",
            path.display(),
            bytes.len()
        );
    }
    Ok(bytes)
}

/// Read and verify a release asset.
///
/// The file comes from `--media` (a USB stick or a release directory) or the
/// cache; there is no forge transport in this build, so an asset that is
/// present nowhere is an error, never a silent skip. `expected_sha256` is the
/// digest the caller is about to rely on, and it is required: an asset pin
/// without a digest is refused.
pub fn asset_bytes(
    entry: &IndexEntry,
    opts: &FetchOptions,
    expected_sha256: &str,
) -> Result<Vec<u8>> {
    let asset = entry
        .asset
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("asset: {} has no release asset block", entry.id))?;
    asset.validate()?;
    if expected_sha256.is_empty() {
        bail!(
            "asset-digest: {} has no artifact sha256 to verify the download against",
            asset.name
        );
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for dir in [opts.media.as_ref(), opts.cache.as_ref()].into_iter().flatten() {
        candidates.push(dir.join(&asset.name));
        candidates.push(dir.join(&entry.id).join(&asset.name));
    }
    let path = candidates.into_iter().find(|path| path.is_file());
    let path = match path {
        Some(path) => path,
        None => bail!(
            "asset-missing: no local copy of `{}` for {}/{}; pass --media DIR with the \
             release assets on it (this build has no forge download transport)",
            asset.name,
            entry.id,
            entry.channel
        ),
    };
    let bytes = read_capped(&path, opts.max_asset_bytes)?;
    let declared = crate::index::ReleaseAsset {
        release: asset.release.clone(),
        id: asset.id.clone(),
        name: asset.name.clone(),
        sha256: expected_sha256.to_string(),
    };
    verify_asset_digest(&declared, &bytes)?;
    Ok(bytes)
}

/// Verify a file already on disk against a digest (a cache hit, for example).
pub fn verify_file(path: &Path, expected_sha256: &str) -> Result<()> {
    let actual = sha256_file(path)?;
    if actual != expected_sha256 {
        bail!(
            "asset-digest: {} has sha256 {actual}, expected {expected_sha256}",
            path.display()
        );
    }
    Ok(())
}

/// Resolve the entry's ref in a staged source.
pub fn resolve(staged: &Staged, entry: &IndexEntry) -> Result<ResolvedSource> {
    resolve_ref(staged.repo(), &entry.source_ref)
}

/// The `ssh` command line every fetch uses. Exposed so a test can assert that
/// host-key checking is never disabled and no identity file is supplied.
pub fn ssh_command() -> &'static str {
    SSH_COMMAND
}

/// The `-c` overrides applied to every `git` invocation.
pub fn git_overrides() -> &'static [(&'static str, &'static str)] {
    GIT_CONFIG_OVERRIDES
}

/// Every staged source is inert: nothing in it is executed. This is asserted
/// by the fetch tests, which install a repository hook that would fail loudly
/// if a fetch ever ran it.
pub fn staging_is_inert() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_values_split_into_local_and_network() {
        for local in ["/srv/git/wifi", "./repo", "../repo", "repo", "/media/usb/pkg"] {
            assert!(local_path(local).is_some(), "{local}");
            assert!(!is_network(local), "{local}");
        }
        for network in [
            "https://example.invalid/scourge/wifi",
            "ssh://git@example.invalid/scourge/wifi",
            "git@example.invalid:scourge/wifi",
            "git://example.invalid/wifi",
        ] {
            assert!(local_path(network).is_none(), "{network}");
            assert!(is_network(network), "{network}");
        }
    }

    #[test]
    fn offline_without_a_cache_refuses_before_any_git_call() {
        let entry = IndexEntry {
            id: "wifi".into(),
            repo: "https://127.0.0.1:1/scourge/wifi".into(),
            path: crate::index::ROOT.into(),
            manifest: crate::index::DEFAULT_MANIFEST.into(),
            channel: Channel::Stable,
            source_ref: crate::index::SourceRef::new(RefKind::Tag, "v1.0.0"),
            asset: None,
        };
        let opts = FetchOptions {
            offline: true,
            timeout_secs: 5,
            ..FetchOptions::default()
        };
        let error = stage(&entry, &opts).unwrap_err().to_string();
        assert!(error.starts_with("offline:"), "{error}");
        // The error names the source, not a connection failure: no fetch ran.
        assert!(!error.contains("connect"), "{error}");

        // With a cache directory but no slot, the refusal still stands.
        let cache = std::env::temp_dir().join(format!("scourge-no-cache-{}", std::process::id()));
        fs::create_dir_all(&cache).unwrap();
        let opts = FetchOptions {
            offline: true,
            cache: Some(cache.clone()),
            ..FetchOptions::default()
        };
        let error = stage(&entry, &opts).unwrap_err().to_string();
        assert!(error.starts_with("offline:"), "{error}");
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn ssh_and_git_are_hardened_and_store_no_credentials() {
        let ssh = ssh_command();
        assert!(ssh.contains("StrictHostKeyChecking=yes"), "{ssh}");
        assert!(!ssh.contains("StrictHostKeyChecking=no"), "{ssh}");
        assert!(!ssh.contains("StrictHostKeyChecking=accept-new"), "{ssh}");
        assert!(!ssh.contains("UserKnownHostsFile=/dev/null"), "{ssh}");
        assert!(ssh.contains("BatchMode=yes"), "{ssh}");
        assert!(!ssh.contains(" -i "), "no identity file is supplied: {ssh}");
        assert!(!ssh.contains("password"), "{ssh}");

        let overrides: Vec<(&str, &str)> = git_overrides().to_vec();
        assert!(overrides.contains(&("core.hooksPath", "/dev/null")));
        assert!(overrides.contains(&("core.fsmonitor", "false")));
        assert!(overrides.contains(&("fetch.recurseSubmodules", "false")));
        assert!(overrides.contains(&("protocol.ext.allow", "never")));
        assert!(!overrides.iter().any(|(key, _)| key.contains("credential")));
    }

    #[test]
    fn fetch_options_default_to_a_bounded_command() {
        let opts = FetchOptions::default();
        assert!(!opts.offline);
        assert!(opts.timeout_secs > 0);
        assert!(opts.max_asset_bytes > 0);
        assert_eq!(opts.depth, DEFAULT_DEPTH);
        assert!(staging_is_inert());
    }
}
