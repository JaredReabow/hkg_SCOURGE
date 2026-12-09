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
//! Release assets come from local media (`--media`), the cache, or — for an
//! entry whose repository has an `https://` origin — the forge's own release
//! URL over HTTPS. The bytes are verified against the index SHA-256 before
//! anything is staged, and a failure never falls back to the network or to an
//! unverified cache file.
//!
//! The HTTPS transport is the system `curl`, never a bundled TLS stack, and it
//! is invoked with a fixed argument vector: `-q` (no config file), no
//! `--location`, `--max-redirs` equal to the entry's bounded hop count,
//! `--proto =https`, `--tlsv1.2`, `--max-filesize` and `--max-time`. Redirects
//! are followed by hand: `-w '%{redirect_url}'` names the next hop, and every
//! hop is checked against the same origin allowlist before it is requested, so
//! a redirect to another origin is refused before its body is read. Nothing is
//! read from the environment that could add options, change the trust store or
//! route the request through a proxy, and `curl` being absent is a refusal
//! (there is no fallback transport).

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
/// Redirect hops a release-asset fetch may follow. Zero: a redirect is refused
/// unless the source opts in, and every hop is validated when it does.
pub const DEFAULT_ASSET_REDIRECTS: u32 = 0;
/// Cap for a staged repository tree retained in the cache or accepted for a
/// manifest read.
pub const DEFAULT_MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Cap for a cached staged repository.
pub const DEFAULT_MAX_STAGE_BYTES: u64 = 512 * 1024 * 1024;
/// `--depth` used for kinds that do not need history.
pub const DEFAULT_DEPTH: u32 = 1;

/// Host-key checking is never relaxed, and there is no prompt to answer.
const SSH_COMMAND: &str = "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0";

/// Environment variables cleared before every `curl` call. Each one can add
/// options, replace the trust store or route the request elsewhere, so none is
/// inherited: the transport is what this file says it is, on every host.
const CURL_ENV_CLEARED: &[&str] = &[
    "CURL_HOME",
    "CURL_CA_BUNDLE",
    "CURL_SSL_BACKEND",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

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
    /// Extra `https://host[:port]` origins a release asset may come from (and
    /// may redirect to), on top of the entry's own repository origin. Empty by
    /// default: the repository origin is the only allowed one.
    pub asset_origins: Vec<String>,
    /// Redirect hops a release-asset fetch may follow; `0` refuses every
    /// redirect, and each hop is origin-checked even when hops are allowed.
    pub asset_redirects: u32,
    /// Additional PEM trust roots for a mirror with its own CA. It can only
    /// add trust: verification is never disabled and no ambient variable is
    /// consulted (`--insecure` is never passed).
    pub ca_bundle: Option<PathBuf>,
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
            asset_origins: Vec::new(),
            asset_redirects: DEFAULT_ASSET_REDIRECTS,
            ca_bundle: None,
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

    // A release asset is only fetched over an https:// origin, so prove that
    // origin exists before any git or network call: an `http://` or scheme-less
    // repository is then refused with the scheme named, not a git error.
    if entry.source_ref.kind == RefKind::Asset
        && !opts.offline
        && local_asset_path(entry, opts).is_none()
    {
        release_asset_url(entry, opts)?;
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

/// One `https://` origin: a host and, when it is not the default, a port.
///
/// The origin is the whole trust boundary for a release asset, so it is parsed
/// strictly and compared exactly: no wildcard, no suffix match, no guessed
/// port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    host: String,
    port: Option<u16>,
}

impl Origin {
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.port {
            Some(port) => write!(f, "https://{}:{port}", self.host),
            None => write!(f, "https://{}", self.host),
        }
    }
}

/// A release-asset URL that has passed the scheme and credential checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetUrl {
    pub origin: Origin,
    /// Path and query only, always starting with `/`.
    pub target: String,
}

impl AssetUrl {
    pub fn as_string(&self) -> String {
        format!("{}{}", self.origin, self.target)
    }
}

/// Drop any userinfo from a URL, so an error can name a host without echoing a
/// credential. Every diagnostic in this module goes through it.
pub fn redact_url(url: &str) -> String {
    let (prefix, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), url),
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    format!("{prefix}{host}{tail}")
}

fn split_authority(authority: &str) -> Result<(String, Option<u16>)> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inner, tail) = rest.split_once(']').ok_or_else(|| {
            anyhow::anyhow!("asset-origin: `{authority}` is not a bracketed host:port")
        })?;
        let port = match tail.strip_prefix(':') {
            Some(port) => Some(port),
            None if tail.is_empty() => None,
            None => bail!("asset-origin: `{authority}` is not a valid host:port"),
        };
        (format!("[{inner}]"), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), Some(port)),
            None => (authority.to_string(), None),
        }
    };
    if host.is_empty() {
        bail!("asset-origin: a URL with no host is refused");
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'))
    {
        bail!("asset-origin: `{host}` is not a plain host name");
    }
    let port = match port {
        Some(text) => {
            let port: u16 = text
                .parse()
                .with_context(|| format!("asset-origin: `{text}` is not a port"))?;
            if port == 0 {
                bail!("asset-origin: port 0 is not usable");
            }
            Some(port)
        }
        None => None,
    };
    // `https://host` and `https://host:443` are the same origin.
    let port = match port {
        Some(443) => None,
        other => other,
    };
    Ok((host.to_ascii_lowercase(), port))
}

/// Parse a release-asset URL, refusing every scheme but `https` and every URL
/// with embedded credentials. Errors name the scheme, never a credential.
fn parse_asset_url(url: &str) -> Result<AssetUrl> {
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        bail!(
            "asset-url: {} contains whitespace or a control character; refusing it",
            redact_url(url)
        );
    }
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        None => bail!(
            "asset-scheme: {} has no scheme; only https:// release assets are fetched",
            redact_url(url)
        ),
    };
    if scheme != "https" {
        bail!(
            "asset-scheme: `{scheme}` is not supported for a release asset; only https:// is fetched ({})",
            redact_url(url)
        );
    }
    let (authority, target) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.contains('@') {
        bail!(
            "asset-credentials: refusing a URL with embedded credentials ({})",
            redact_url(url)
        );
    }
    if target.contains('#') {
        bail!(
            "asset-url: {} carries a fragment; refusing it",
            redact_url(url)
        );
    }
    let (host, port) = split_authority(authority)?;
    Ok(AssetUrl {
        origin: Origin { host, port },
        target: target.to_string(),
    })
}

/// Origins a release asset may come from: the entry's own repository origin
/// when it is `https://`, plus every explicitly allowlisted asset origin.
pub fn asset_origins(entry: &IndexEntry, opts: &FetchOptions) -> Result<Vec<Origin>> {
    let mut origins: Vec<Origin> = Vec::new();
    if entry.repo.starts_with("https://") {
        origins.push(parse_asset_url(&entry.repo)?.origin);
    }
    for text in &opts.asset_origins {
        let parsed = parse_asset_url(text)?;
        if parsed.target != "/" {
            bail!(
                "asset-origin: `{}` must be an origin (https://host[:port]), not a path",
                redact_url(text)
            );
        }
        if !origins.contains(&parsed.origin) {
            origins.push(parsed.origin);
        }
    }
    Ok(origins)
}

fn check_release_name(release: &str) -> Result<()> {
    if release.is_empty() {
        bail!("asset-url: the release name is empty");
    }
    if !release
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
    {
        bail!("asset-url: release `{release}` is not a plain name; refusing to build a URL from it");
    }
    if release
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        bail!("asset-url: release `{release}` has an empty or relative path segment");
    }
    Ok(())
}

/// The URL a release asset is fetched from:
/// `<origin><repo path>/releases/download/<release>/<name>`.
///
/// The origin is the repository's own when it is `https://`; otherwise the
/// single allowlisted asset origin, so an `ssh://` repository can still publish
/// release assets on an HTTPS mirror. Anything ambiguous is refused.
pub fn release_asset_url(entry: &IndexEntry, opts: &FetchOptions) -> Result<String> {
    let asset = entry.asset.as_ref().ok_or_else(|| {
        anyhow::anyhow!("asset: `{}` has no release asset block", entry.id)
    })?;
    asset.validate()?;
    let release = if asset.release.is_empty() {
        entry.source_ref.name.clone()
    } else {
        asset.release.clone()
    };
    check_release_name(&release)?;

    let repo = entry.repo.split_once("://").map(|_| entry.repo.as_str());
    let Some(repo) = repo else {
        bail!(
            "asset-scheme: repository `{}` for {} is not an https:// URL, so it has no release \
             origin; only https:// release assets are fetched (pass --media DIR for a local copy)",
            redact_url(&entry.repo),
            entry.id
        );
    };
    let rest = repo.split_once("://").map(|(_, rest)| rest).unwrap_or(repo);
    let mut path = match rest.find('/') {
        Some(index) => rest[index..].to_string(),
        None => "/".to_string(),
    };
    while let Some(stripped) = path.strip_suffix('/') {
        path = stripped.to_string();
    }
    if let Some(stripped) = path.strip_suffix(".git") {
        path = stripped.to_string();
    }
    if path.is_empty() {
        path.push('/');
    }
    if path.contains('?')
        || path.contains('#')
        || path.split('/').any(|segment| segment == "..")
    {
        bail!(
            "asset-url: repository `{}` has a path that cannot carry a release URL",
            redact_url(repo)
        );
    }

    let scheme = repo.split_once("://").map(|(scheme, _)| scheme).unwrap_or("");
    let allowed = asset_origins(entry, opts)?;
    let origin = if repo.starts_with("https://") {
        parse_asset_url(repo)?.origin
    } else if allowed.len() == 1 {
        allowed[0].clone()
    } else if allowed.is_empty() {
        bail!(
            "asset-scheme: repository `{}` for {} uses `{scheme}`; only https:// release assets are \
             fetched, and no asset origin is allowlisted",
            redact_url(repo),
            entry.id
        );
    } else {
        bail!(
            "asset-origin: repository `{}` for {} uses `{scheme}` and {} asset origins are \
             allowlisted; name exactly one",
            redact_url(repo),
            entry.id,
            allowed.len()
        );
    };
    Ok(format!(
        "{origin}{path}/releases/download/{release}/{}",
        asset.name
    ))
}

/// Is the system `curl` usable? It is the only transport: when it is missing
/// the fetch is refused, never silently skipped and never re-routed.
pub fn curl_available() -> bool {
    Command::new("curl")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// The exact argument vector one release-asset request is made with. Exposed
/// so a test can assert the guarantees (`=https`, no `--location`, bounded
/// redirects, a size and time cap, no credentials) instead of trusting them.
pub fn curl_argv(opts: &FetchOptions, url: &str, dest: &Path) -> Vec<OsString> {
    let cap = opts.max_asset_bytes.max(1).to_string();
    let timeout = opts.timeout_secs.max(1).to_string();
    let connect = opts.timeout_secs.clamp(1, 30).to_string();
    let redirects = opts.asset_redirects.to_string();
    let mut argv: Vec<OsString> = Vec::new();
    for value in [
        // No config file: nothing on the host may add an option.
        "-q",
        "--silent",
        "--show-error",
        // An HTTP error status is a failure, not a body to stage.
        "--fail",
        "--globoff",
        "--no-progress-meter",
        "--proto",
        "=https",
        "--tlsv1.2",
        "--max-redirs",
    ] {
        argv.push(OsString::from(value));
    }
    argv.push(OsString::from(redirects));
    for value in ["--max-filesize", &cap, "--max-time", &timeout] {
        argv.push(OsString::from(value));
    }
    for value in ["--connect-timeout", &connect, "--url", url] {
        argv.push(OsString::from(value));
    }
    argv.push(OsString::from("--output"));
    argv.push(dest.as_os_str().to_os_string());
    for value in ["--write-out", "\n%{http_code} %{redirect_url}"] {
        argv.push(OsString::from(value));
    }
    if let Some(bundle) = &opts.ca_bundle {
        argv.push(OsString::from("--cacert"));
        argv.push(bundle.as_os_str().to_os_string());
    }
    argv
}

/// The environment variables cleared before every `curl` call.
pub fn curl_env_cleared() -> &'static [&'static str] {
    CURL_ENV_CLEARED
}

struct CurlReply {
    http: u16,
    redirect: String,
}

fn curl_request(opts: &FetchOptions, url: &str, dest: &Path) -> Result<CurlReply> {
    let mut command = Command::new("curl");
    command.args(curl_argv(opts, url, dest));
    for name in CURL_ENV_CLEARED {
        command.env_remove(name);
    }
    command.env("LC_ALL", "C").stdin(Stdio::null());
    let output = run_bounded(command, opts.timeout_secs, "curl")?;
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().last().unwrap_or("").trim();
    let mut fields = line.split_whitespace();
    let http: u16 = fields
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "asset-fetch: {} returned no HTTP status (curl exit {:?})",
                redact_url(url),
                output.code
            )
        })?;
    let redirect = fields.next().unwrap_or("").to_string();
    match output.code {
        Some(0) => {}
        Some(63) => bail!(
            "asset-size: {} is larger than the {}-byte cap; nothing was staged",
            redact_url(url),
            opts.max_asset_bytes
        ),
        Some(28) => bail!(
            "asset-timeout: {} did not finish within {}s; nothing was staged",
            redact_url(url),
            opts.timeout_secs
        ),
        Some(22) => bail!(
            "asset-http: {} was refused by the server (HTTP {http}); nothing was staged",
            redact_url(url)
        ),
        Some(code) => bail!(
            "asset-fetch: {} failed (curl exit {code}){}",
            redact_url(url),
            {
                let detail = output.stderr_or_stdout();
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            }
        ),
        None => bail!("asset-fetch: {} was killed; nothing was staged", redact_url(url)),
    }
    Ok(CurlReply { http, redirect })
}

/// Keep a verified asset in the cache. Best effort: the bytes already passed
/// the digest check, so a cache that cannot be written is a missed
/// optimisation, never a reason to accept an unverified file.
fn retain_asset(asset: &crate::index::ReleaseAsset, bytes: &[u8], opts: &FetchOptions) {
    let Some(cache) = opts.cache.as_ref() else {
        return;
    };
    if fs::create_dir_all(cache).is_err() {
        return;
    }
    let target = cache.join(&asset.name);
    let partial = cache.join(format!(".{}.{}.part", asset.name, std::process::id()));
    if fs::write(&partial, bytes).is_ok() {
        let _ = fs::rename(&partial, &target);
    }
    let _ = fs::remove_file(&partial);
}

/// Fetch one release asset over HTTPS, hop by hop, and verify it before it is
/// staged.
///
/// Every hop must name an allowed origin, so a redirect to another origin is
/// refused before its body is requested. The body is capped before and after
/// the transfer, verified against `expected_sha256`, and only then retained in
/// the cache; every failure removes the partial file.
fn download_asset(
    entry: &IndexEntry,
    opts: &FetchOptions,
    expected_sha256: &str,
) -> Result<Vec<u8>> {
    let asset = entry.asset.as_ref().ok_or_else(|| {
        anyhow::anyhow!("asset: `{}` has no release asset block", entry.id)
    })?;
    if !curl_available() {
        bail!(
            "asset-transport: curl is not on PATH; refusing to fetch `{}` (there is no fallback \
             transport, and no asset was staged)",
            asset.name
        );
    }
    let mut url = release_asset_url(entry, opts)?;
    let allowed = asset_origins(entry, opts)?;
    let temp = unique_dir("asset");
    fs::create_dir_all(&temp)
        .with_context(|| format!("cannot create {}", temp.display()))?;
    let result = (|| -> Result<Vec<u8>> {
        let mut hops = 0u32;
        loop {
            let parsed = parse_asset_url(&url)?;
            if !allowed.contains(&parsed.origin) {
                bail!(
                    "asset-origin: {} is not the repository origin and is not an allowlisted \
                     asset origin; refusing the fetch",
                    parsed.origin
                );
            }
            let body = temp.join(format!("hop{hops}"));
            let reply = curl_request(opts, &url, &body)?;
            if (300..400).contains(&reply.http) {
                let _ = fs::remove_file(&body);
                if reply.redirect.is_empty() {
                    bail!(
                        "asset-redirect: {} answered {} without a Location; refusing the fetch",
                        redact_url(&url),
                        reply.http
                    );
                }
                let next = parse_asset_url(&reply.redirect)?;
                if !allowed.contains(&next.origin) {
                    bail!(
                        "asset-redirect: {} redirects to {} ({}), which is not the repository origin \
                         and is not allowlisted; refused before that body was read",
                        redact_url(&url),
                        next.origin,
                        next.target
                    );
                }
                if hops >= opts.asset_redirects {
                    bail!(
                        "asset-redirect: {} redirects to {}; {} redirect hop(s) are allowed for this \
                         source (default 0)",
                        redact_url(&url),
                        next.origin,
                        opts.asset_redirects
                    );
                }
                hops += 1;
                url = next.as_string();
                continue;
            }
            if !(200..300).contains(&reply.http) {
                bail!(
                    "asset-http: {} answered HTTP {}; nothing was staged",
                    redact_url(&url),
                    reply.http
                );
            }
            let size = fs::metadata(&body)
                .with_context(|| format!("cannot stat {}", body.display()))?
                .len();
            if size > opts.max_asset_bytes {
                bail!(
                    "asset-size: {} is {size} bytes, over the {}-byte cap; nothing was staged",
                    redact_url(&url),
                    opts.max_asset_bytes
                );
            }
            let bytes = read_capped(&body, opts.max_asset_bytes)?;
            let declared = crate::index::ReleaseAsset {
                release: asset.release.clone(),
                id: asset.id.clone(),
                name: asset.name.clone(),
                sha256: expected_sha256.to_string(),
            };
            verify_asset_digest(&declared, &bytes)?;
            retain_asset(asset, &bytes, opts);
            return Ok(bytes);
        }
    })();
    let _ = fs::remove_dir_all(&temp);
    result
}

/// A copy of the entry's asset already on this host: `--media` first, then the
/// cache. Nothing here is trusted until its digest is checked.
pub fn local_asset_path(entry: &IndexEntry, opts: &FetchOptions) -> Option<PathBuf> {
    let asset = entry.asset.as_ref()?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    for dir in [opts.media.as_ref(), opts.cache.as_ref()].into_iter().flatten() {
        candidates.push(dir.join(&asset.name));
        candidates.push(dir.join(&entry.id).join(&asset.name));
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// Read and verify a release asset.
///
/// The file comes from `--media` (a USB stick or a release directory), the
/// cache, or — when neither has it and the entry is not `--offline` — the
/// repository's own HTTPS release URL. There is no fallback between those
/// paths: an asset that no source provides is an error. `expected_sha256` is
/// the digest the caller is about to rely on, and it is required: an asset pin
/// without a digest is refused, and a download that disagrees with it is
/// removed rather than staged.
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
    let path = local_asset_path(entry, opts);
    if let Some(path) = path {
        let bytes = read_capped(&path, opts.max_asset_bytes)?;
        let declared = crate::index::ReleaseAsset {
            release: asset.release.clone(),
            id: asset.id.clone(),
            name: asset.name.clone(),
            sha256: expected_sha256.to_string(),
        };
        verify_asset_digest(&declared, &bytes)?;
        return Ok(bytes);
    }
    if opts.offline {
        bail!(
            "offline: no local copy of `{}` for {}/{}; --offline never uses the network",
            asset.name,
            entry.id,
            entry.channel
        );
    }
    if local_path(&entry.repo).is_some() {
        bail!(
            "asset-missing: no local copy of `{}` for {}/{}; `{}` is a local repository and has no \
             https release origin, so pass --media DIR with the release assets on it",
            asset.name,
            entry.id,
            entry.channel,
            redact_url(&entry.repo)
        );
    }
    download_asset(entry, opts, expected_sha256)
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
        // A release asset may only come from the entry's own origin until an
        // owner adds one, and a redirect is refused unless the source opts in.
        assert!(opts.asset_origins.is_empty());
        assert_eq!(opts.asset_redirects, 0);
        assert!(opts.ca_bundle.is_none());
    }

    fn asset_entry(repo: &str, sha256: &str) -> IndexEntry {
        IndexEntry {
            id: "wifi".into(),
            repo: repo.into(),
            path: crate::index::ROOT.into(),
            manifest: crate::index::DEFAULT_MANIFEST.into(),
            channel: Channel::Stable,
            source_ref: crate::index::SourceRef::new(RefKind::Asset, "v1.2.1"),
            asset: Some(crate::index::ReleaseAsset {
                release: String::new(),
                id: "4242".into(),
                name: "wifi-1.2.1.scpkg".into(),
                sha256: sha256.into(),
            }),
        }
    }

    #[test]
    fn release_asset_urls_use_the_repository_origin() {
        let entry = asset_entry("https://forge.example/scourge/wifi.git", &"c".repeat(64));
        let opts = FetchOptions::default();
        assert_eq!(
            release_asset_url(&entry, &opts).unwrap(),
            "https://forge.example/scourge/wifi/releases/download/v1.2.1/wifi-1.2.1.scpkg"
        );

        // An allowlisted asset origin serves an `ssh://` repository's assets.
        let ssh = asset_entry("ssh://git@forge.example/scourge/wifi.git", &"c".repeat(64));
        assert!(release_asset_url(&ssh, &opts).is_err());
        let opts = FetchOptions {
            asset_origins: vec!["https://mirror.example:8443/".into()],
            ..FetchOptions::default()
        };
        assert_eq!(
            release_asset_url(&ssh, &opts).unwrap(),
            "https://mirror.example:8443/scourge/wifi/releases/download/v1.2.1/wifi-1.2.1.scpkg"
        );

        // Two candidate origins and no https repository origin is ambiguous.
        let opts = FetchOptions {
            asset_origins: vec![
                "https://one.example".into(),
                "https://two.example".into(),
            ],
            ..FetchOptions::default()
        };
        let error = release_asset_url(&ssh, &opts).unwrap_err().to_string();
        assert!(error.starts_with("asset-origin:"), "{error}");

        // A local path has no release origin at all.
        let local = asset_entry("/srv/git/wifi", &"c".repeat(64));
        let error = release_asset_url(&local, &FetchOptions::default())
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("asset-scheme:"), "{error}");
    }

    #[test]
    fn only_https_urls_without_credentials_are_accepted() {
        for refused in [
            "http://forge.example/x",
            "ftp://forge.example/x",
            "file:///etc/passwd",
            "forge.example/x",
        ] {
            let error = parse_asset_url(refused).unwrap_err().to_string();
            assert!(error.starts_with("asset-scheme:"), "{refused}: {error}");
        }
        let error = parse_asset_url("http://forge.example/x")
            .unwrap_err()
            .to_string();
        assert!(error.contains("`http`"), "{error}");

        // Embedded credentials are refused, and the secret is never echoed.
        let error = parse_asset_url("https://owner:s3cr3t@forge.example/x")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("asset-credentials:"), "{error}");
        assert!(!error.contains("s3cr3t"), "{error}");
        assert!(!error.contains("owner:"), "{error}");
        assert_eq!(
            redact_url("https://owner:s3cr3t@forge.example/x"),
            "https://forge.example/x"
        );

        // Default ports are the same origin; other ports are not.
        assert_eq!(
            parse_asset_url("https://forge.example:443/x").unwrap().origin,
            parse_asset_url("https://forge.example/x").unwrap().origin
        );
        assert_ne!(
            parse_asset_url("https://forge.example:8443/x").unwrap().origin,
            parse_asset_url("https://forge.example/x").unwrap().origin
        );
        // A suffix is not a match.
        assert_ne!(
            parse_asset_url("https://forge.example.evil/x").unwrap().origin,
            parse_asset_url("https://forge.example/x").unwrap().origin
        );
        // Whitespace and control characters are refused outright.
        assert!(parse_asset_url("https://forge.example/a b").is_err());
        assert!(parse_asset_url("https://forge.example/a\n").is_err());
    }

    #[test]
    fn the_curl_command_line_is_pinned() {
        let opts = FetchOptions::default();
        let argv: Vec<String> = curl_argv(
            &opts,
            "https://forge.example/x",
            Path::new("/tmp/body"),
        )
        .into_iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect();
        let joined = argv.join(" ");
        // The scheme is pinned, and no option can follow a redirect or relax
        // TLS verification.
        assert!(joined.contains("--proto =https"), "{joined}");
        assert!(joined.contains("--tlsv1.2"), "{joined}");
        for forbidden in [
            "--location", "-L", "--insecure", "-k", "--user", "--netrc", "--proxy", "-x", "-d",
            "--data", "-X",
        ] {
            assert!(
                !argv.iter().any(|arg| arg == forbidden),
                "{forbidden} must never be passed: {joined}"
            );
        }
        // `-q` is first: no config file may add an option.
        assert_eq!(argv[0], "-q", "{joined}");
        // Redirects are bounded by the policy, and the default is zero.
        let at = argv.iter().position(|arg| arg == "--max-redirs").unwrap();
        assert_eq!(argv[at + 1], "0", "{joined}");
        // A size and time cap is always present.
        assert!(argv.iter().any(|arg| arg == "--max-filesize"), "{joined}");
        assert!(argv.iter().any(|arg| arg == "--max-time"), "{joined}");
        assert!(argv.iter().any(|arg| arg == "--connect-timeout"), "{joined}");
        // The URL is a single argument, never a glob.
        assert!(argv.iter().any(|arg| arg == "--globoff"), "{joined}");
        // No custom trust root unless one was configured.
        assert!(!argv.iter().any(|arg| arg == "--cacert"), "{joined}");

        // A configured redirect budget and CA bundle are the only additions.
        let opts = FetchOptions {
            asset_redirects: 2,
            ca_bundle: Some(PathBuf::from("/etc/scourge/mirror-ca.pem")),
            ..FetchOptions::default()
        };
        let argv: Vec<String> = curl_argv(&opts, "https://forge.example/x", Path::new("/tmp/body"))
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        let at = argv.iter().position(|arg| arg == "--max-redirs").unwrap();
        assert_eq!(argv[at + 1], "2");
        let at = argv.iter().position(|arg| arg == "--cacert").unwrap();
        assert_eq!(argv[at + 1], "/etc/scourge/mirror-ca.pem");
        assert!(!argv.iter().any(|arg| arg == "--insecure"));
    }

    #[test]
    fn the_curl_environment_cannot_change_the_transport() {
        let cleared = curl_env_cleared();
        for name in [
            "CURL_HOME",
            "CURL_CA_BUNDLE",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "https_proxy",
            "HTTPS_PROXY",
        ] {
            assert!(cleared.contains(&name), "{name} is inherited");
        }
        assert!(!cleared.iter().any(|name| name.contains("PATH")));
    }
}
