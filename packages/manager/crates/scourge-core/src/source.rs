// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Source identity, ref resolution and the `sources.lock` candidate pins.
//!
//! Three things are deliberately kept apart:
//!
//! * **discovery** — an index entry's `ref` (`tag|commit|branch|asset`),
//! * **resolution** — that ref turned into a full commit,
//! * **installation** — the pin recorded here and in the receipt.
//!
//! Resolution never falls back: a tag that moved, a branch that was rewritten
//! or an asset whose digest disagrees is an error, never a silent re-pin. The
//! full commit is authoritative; `1.2.1dev+abc1234` is a display string built
//! from it and is never compared for identity.
//!
//! Fetching is out of scope here: [`resolve_ref`] works on a local checkout,
//! which is what a fetch stages. WS4b adds `source add|list|check|switch`.

use crate::index::{
    is_full_commit, validate_repo, validate_sha256, validate_subdir, Channel, Index, IndexEntry,
    ReleaseAsset, RefKind, SourceRef,
};
use crate::manifest::{validate_package_version, PackageVersion};
use crate::util::{atomic_write, now_epoch, sha256_bytes};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Characters in a display version's commit suffix.
pub const SHORT_COMMIT_LEN: usize = 7;

/// A requested ref resolved to the commit it names *now*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSource {
    pub requested: SourceRef,
    /// Full 40-hex commit. Annotated tags are peeled to their commit.
    pub commit: String,
}

impl ResolvedSource {
    pub fn full_commit(&self) -> &str {
        &self.commit
    }
}

/// What changed between two candidate pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    /// Same commit, same artifact digest and same manifest: nothing to do.
    Same,
    /// New commit. Checked first, because it is the authoritative signal and
    /// catches a branch that kept the manifest version.
    CommitChanged,
    /// Same commit, but different artifact bytes or manifest digest: the tree
    /// was rewritten, or a release asset was replaced under the same tag.
    ArtifactChanged,
}

/// Immutable source identity: `(repo, full commit, subdir, manifest sha256,
/// artifact sha256)`, plus the `(release, asset)` half when the source is a
/// release asset.
///
/// Discovery is not part of identity — two different refs pointing at one
/// commit are one source — but the artifact bytes are: an asset re-uploaded
/// under the same tag and commit is a different source even when its manifest
/// is byte-identical, because `bundle_sha256` changed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceIdentity {
    pub repo: String,
    pub subdir: String,
    pub commit: String,
    /// Release tag (empty for non-asset sources).
    pub release: String,
    /// Asset id or name within that release (empty for non-asset sources).
    pub asset: String,
    /// Digest of the manifest document.
    pub manifest_sha256: String,
    /// Digest of the artifact bytes. Required for an asset source, because the
    /// asset's bytes are the artifact; empty for a plain checkout.
    pub bundle_sha256: String,
}

impl SourceIdentity {
    pub fn new(
        entry: &IndexEntry,
        commit: &str,
        manifest_sha256: &str,
        bundle_sha256: Option<&str>,
    ) -> Result<SourceIdentity> {
        entry.identity_fields(commit, manifest_sha256)?;
        let is_asset = entry.source_ref.kind == RefKind::Asset;
        let asset_identity = entry.asset_identity().transpose()?;
        if is_asset && asset_identity.is_none() {
            bail!(
                "asset: `{}` refs kind asset without an asset name and sha256",
                entry.id
            );
        }
        let (release, asset) = match asset_identity {
            Some(identity) => (identity.release, identity.asset),
            None => (String::new(), String::new()),
        };
        match (is_asset, bundle_sha256) {
            (true, None) => bail!(
                "asset-digest: `{}` is a release asset but no artifact digest was given",
                entry.id
            ),
            (_, Some(digest)) => validate_sha256(digest)
                .with_context(|| format!("asset `{}` artifact digest", entry.id))?,
            (false, None) => {}
        }
        Ok(SourceIdentity {
            repo: entry.repo.clone(),
            subdir: entry.subdir().to_string(),
            commit: commit.to_string(),
            release,
            asset,
            manifest_sha256: manifest_sha256.to_string(),
            bundle_sha256: bundle_sha256.unwrap_or_default().to_string(),
        })
    }

    /// Stable string form, for audit lines and set membership.
    pub fn key(&self) -> String {
        let mut key = format!(
            "{}@{}:{}#manifest:{}",
            self.repo, self.commit, self.subdir, self.manifest_sha256
        );
        if !self.bundle_sha256.is_empty() {
            key.push_str(&format!("#bundle:{}", self.bundle_sha256));
        }
        if !self.release.is_empty() {
            key.push_str(&format!("#{}:{}", self.release, self.asset));
        }
        key
    }
}

/// Update detection, most authoritative signal first:
///
/// 1. the resolved commit (a branch that moved, a rewritten tag),
/// 2. the artifact digest (an asset re-uploaded under the same tag/commit),
/// 3. the manifest digest (same commit, different tree),
/// 4. the asset identity (a different asset under the same release).
///
/// A manifest version that did not move is never treated as "no update".
pub fn update_kind(previous: &SourceIdentity, next: &SourceIdentity) -> UpdateKind {
    if previous.commit != next.commit {
        UpdateKind::CommitChanged
    } else if previous.bundle_sha256 != next.bundle_sha256
        || previous.manifest_sha256 != next.manifest_sha256
        || previous.release != next.release
        || previous.asset != next.asset
    {
        UpdateKind::ArtifactChanged
    } else {
        UpdateKind::Same
    }
}

/// First seven characters of a full commit.
pub fn short_commit(commit: &str) -> Result<&str> {
    if !is_full_commit(commit) {
        bail!("commit: `{commit}` is not a full 40-hex commit");
    }
    Ok(&commit[..SHORT_COMMIT_LEN])
}

/// Display version for a resolved source: the manifest version plus the short
/// commit, e.g. `1.2.1dev+abc1234`. Any build metadata the manifest already
/// carried is replaced, so the result always parses as a package version.
///
/// This string is for the user interface only. Identity and update decisions
/// use [`SourceIdentity`], never this value.
pub fn display_version(manifest_version: &str, commit: &str) -> Result<String> {
    validate_package_version(manifest_version)?;
    let base = manifest_version
        .split_once('+')
        .map(|(base, _)| base)
        .unwrap_or(manifest_version);
    let display = format!("{base}+{}", short_commit(commit)?);
    validate_package_version(&display)
        .with_context(|| format!("cannot build a display version from `{manifest_version}`"))?;
    Ok(display)
}

/// Numeric core of the display version, i.e. the value range comparison sees.
pub fn display_version_core(manifest_version: &str) -> Result<Vec<u64>> {
    Ok(PackageVersion::parse(manifest_version)?.core())
}

/// Resolve a ref in a local checkout to a full commit.
///
/// * `tag` / `asset` — `refs/tags/<name>`, peeled with `^{commit}` so an
///   annotated tag resolves to its commit rather than its tag object;
/// * `branch` — `refs/heads/<name>`, then `refs/remotes/origin/<name>` for a
///   checkout that only holds the fetched remote branch;
/// * `commit` — the object itself, which must already be 7-40 hex.
///
/// A ref that does not resolve is `ref-missing`. There is no kind fallback.
pub fn resolve_ref(repo: &Path, source_ref: &SourceRef) -> Result<ResolvedSource> {
    source_ref.validate()?;
    if !repo.is_dir() {
        bail!("repo: {} is not a directory", repo.display());
    }
    let candidates: Vec<String> = match source_ref.kind {
        RefKind::Tag | RefKind::Asset => vec![format!("refs/tags/{}^{{commit}}", source_ref.name)],
        RefKind::Branch => vec![
            format!("refs/heads/{}^{{commit}}", source_ref.name),
            format!("refs/remotes/origin/{}^{{commit}}", source_ref.name),
        ],
        RefKind::Commit => vec![format!("{}^{{commit}}", source_ref.name)],
    };
    for candidate in candidates {
        if let Some(commit) = rev_parse(repo, &candidate)? {
            if !is_full_commit(&commit) {
                bail!(
                    "commit: git resolved `{candidate}` to `{commit}`, which is not a full commit"
                );
            }
            return Ok(ResolvedSource {
                requested: source_ref.clone(),
                commit,
            });
        }
    }
    bail!(
        "ref-missing: {} does not resolve in {}",
        source_ref,
        repo.display()
    )
}

/// Verify a downloaded release asset against the digest the index declared.
/// A mismatch is a hard stop: the bytes are never accepted, and no amount of
/// retrying turns them into the expected artifact.
pub fn verify_asset_digest(asset: &ReleaseAsset, data: &[u8]) -> Result<()> {
    asset.validate()?;
    let actual = sha256_bytes(data);
    if actual != asset.sha256 {
        bail!(
            "asset-digest: `{}` has sha256 {actual}, index pins {}",
            asset.name,
            asset.sha256
        );
    }
    Ok(())
}

fn rev_parse(repo: &Path, spec: &str) -> Result<Option<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(spec)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .context("cannot run git; a source checkout needs git on PATH")?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Ok(if text.is_empty() { None } else { Some(text) });
    }
    // `--quiet --verify` exits 1 for a missing ref and 128 for a missing or
    // broken repository. Only the former is "not found".
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    bail!(
        "repo: git rev-parse {spec} failed in {}: {}",
        repo.display(),
        stderr.trim()
    )
}

/// Schema of the `sources.lock` document.
pub const LOCK_SCHEMA: u32 = 1;

fn default_subdir() -> String {
    crate::index::ROOT.to_string()
}

/// One candidate pin. This is what was *resolved*, not what is installed:
/// installation lives in the receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedSource {
    pub id: String,
    pub repo: String,
    #[serde(default = "default_subdir")]
    pub subdir: String,
    /// The discovery ref as `kind:name`, so a later `check` can tell a moved
    /// tag from a rewritten branch.
    #[serde(
        serialize_with = "serialize_source_ref",
        deserialize_with = "deserialize_source_ref"
    )]
    pub requested_ref: SourceRef,
    pub resolved_commit: String,
    pub channel: Channel,
    /// Digest of the manifest document (`Plan.bundle_sha256` is this same
    /// digest). Never the artifact digest.
    pub manifest_sha256: String,
    /// Digest of the downloaded artifact bytes. Required when
    /// `requested_ref.kind` is `asset`, where the artifact is the asset.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bundle_sha256: String,
    /// Asset id (or name when the forge reports no id) for an asset pin.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub asset: String,
    /// Digest naming this exact pin ([`pin_id`]). Recorded so a caller can say
    /// which pin it expects (`source switch --expected-pin`) and so a
    /// hand-edited lock is caught; when absent it is computed on demand.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pin_id: String,
    pub fetched_at: u64,
}

impl LockedSource {
    pub fn identity(&self) -> Result<SourceIdentity> {
        if !is_full_commit(&self.resolved_commit) {
            bail!(
                "commit: lock entry `{}` has `{}`, which is not a full commit",
                self.id,
                self.resolved_commit
            );
        }
        validate_sha256(&self.manifest_sha256)?;
        if !self.bundle_sha256.is_empty() {
            validate_sha256(&self.bundle_sha256)?;
        }
        let (release, asset) = match self.requested_ref.kind {
            RefKind::Asset => {
                if self.bundle_sha256.is_empty() {
                    bail!(
                        "asset-digest: lock entry `{}` pins an asset without a bundle_sha256",
                        self.id
                    );
                }
                if self.asset.is_empty() {
                    bail!(
                        "asset-digest: lock entry `{}` pins an asset without its asset id",
                        self.id
                    );
                }
                (self.requested_ref.name.clone(), self.asset.clone())
            }
            _ => {
                if !self.asset.is_empty() {
                    bail!(
                        "lock-field: lock entry `{}` carries an asset id but ref kind is {}",
                        self.id,
                        self.requested_ref.kind
                    );
                }
                (String::new(), String::new())
            }
        };
        Ok(SourceIdentity {
            repo: self.repo.clone(),
            subdir: if self.subdir.is_empty() {
                crate::index::ROOT.to_string()
            } else {
                self.subdir.clone()
            },
            commit: self.resolved_commit.clone(),
            release,
            asset,
            manifest_sha256: self.manifest_sha256.clone(),
            bundle_sha256: self.bundle_sha256.clone(),
        })
    }

    fn validate(&self) -> Result<()> {
        if !crate::manifest::valid_id(&self.id) {
            bail!("id: lock entry has invalid package id `{}`", self.id);
        }
        validate_repo(&self.repo)?;
        validate_subdir(if self.subdir.is_empty() {
            crate::index::ROOT
        } else {
            &self.subdir
        })?;
        self.requested_ref.validate()?;
        self.identity()?;
        if !self.pin_id.is_empty() {
            let computed = pin_id(self)?;
            if computed != self.pin_id {
                bail!(
                    "pin-id: lock entry `{}` records pin `{}` but its content hashes to `{computed}`",
                    self.id,
                    self.pin_id
                );
            }
        }
        Ok(())
    }
}

/// The `sources.lock` document: candidate pins only, no installed state and no
/// signing material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceLock {
    pub schema: u32,
    pub sources: Vec<LockedSource>,
}

impl Default for SourceLock {
    fn default() -> Self {
        SourceLock {
            schema: LOCK_SCHEMA,
            sources: Vec::new(),
        }
    }
}

impl SourceLock {
    /// Read the lock. A missing file is an empty lock, not an error: nothing
    /// has been pinned yet.
    pub fn load(path: &Path) -> Result<SourceLock> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SourceLock::default())
            }
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", path.display()))
            }
        };
        let lock: SourceLock = serde_json::from_str(&text)
            .map_err(|error| anyhow::anyhow!("lock-field: {error}"))
            .with_context(|| format!("cannot parse {}", path.display()))?;
        lock.validate()
            .with_context(|| format!("invalid {}", path.display()))?;
        Ok(lock)
    }

    /// Replace the lock atomically in its own directory.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(path, &bytes, 0o644, 0, 0, None)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    pub fn get(&self, id: &str, channel: Channel) -> Option<&LockedSource> {
        self.sources
            .iter()
            .find(|entry| entry.id == id && entry.channel == channel)
    }

    /// Insert or replace one pin. Returns the pin it replaced, so a switch can
    /// report what it moved away from.
    pub fn upsert(&mut self, entry: LockedSource) -> Result<Option<LockedSource>> {
        entry.validate()?;
        for existing in &mut self.sources {
            if existing.id == entry.id && existing.channel == entry.channel {
                let previous = existing.clone();
                *existing = entry;
                return Ok(Some(previous));
            }
        }
        self.sources.push(entry);
        Ok(None)
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != LOCK_SCHEMA {
            bail!(
                "lock-schema: unsupported sources.lock schema {} (want {LOCK_SCHEMA})",
                self.schema
            );
        }
        let mut seen = std::collections::HashSet::new();
        for entry in &self.sources {
            entry.validate()?;
            if !seen.insert((entry.id.as_str(), entry.channel)) {
                bail!(
                    "lock-duplicate: {} appears twice in channel {}",
                    entry.id,
                    entry.channel
                );
            }
        }
        Ok(())
    }
}

/// Build a candidate pin from a resolved ref. An asset source must supply the
/// artifact digest: a pin without the bytes it means is not a pin.
pub fn lock_entry(
    entry: &IndexEntry,
    resolved: &ResolvedSource,
    manifest_sha256: &str,
    bundle_sha256: Option<&str>,
) -> Result<LockedSource> {
    let asset = match entry.asset_identity() {
        Some(identity) => Some(identity?.asset),
        None => None,
    };
    if asset.is_some() && bundle_sha256.unwrap_or_default().is_empty() {
        bail!(
            "asset-digest: locking `{}` requires the artifact sha256 (bundle_sha256)",
            entry.id
        );
    }
    let locked = LockedSource {
        id: entry.id.clone(),
        repo: entry.repo.clone(),
        subdir: entry.subdir().to_string(),
        requested_ref: resolved.requested.clone(),
        resolved_commit: resolved.commit.clone(),
        channel: entry.channel,
        manifest_sha256: manifest_sha256.to_string(),
        bundle_sha256: bundle_sha256.unwrap_or_default().to_string(),
        asset: asset.unwrap_or_default(),
        pin_id: String::new(),
        fetched_at: now_epoch(),
    };
    let mut locked = locked;
    locked.pin_id = pin_id(&locked)?;
    locked.validate()?;
    Ok(locked)
}

fn serialize_source_ref<S: serde::Serializer>(
    source_ref: &SourceRef,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&source_ref.to_string())
}

/// Digest naming one pin.
///
/// `sha256("scourge-pin@1|<repo>|<commit>|<subdir>|<artifact>|<channel>|<manifest>")`,
/// where `artifact` is the downloaded artifact digest for a release asset and
/// the manifest digest for a checkout (a checkout's artifact is its manifest).
/// Both digests are in the preimage: a pin id that ignored the manifest digest
/// would let a same-commit rewrite pass a compare-and-swap check.
pub fn pin_id(locked: &LockedSource) -> Result<String> {
    locked.identity()?;
    Ok(pin_digest(
        &locked.repo,
        &locked.resolved_commit,
        if locked.subdir.is_empty() {
            crate::index::ROOT
        } else {
            &locked.subdir
        },
        &locked.bundle_sha256,
        locked.channel,
        &locked.manifest_sha256,
    ))
}

fn pin_digest(
    repo: &str,
    commit: &str,
    subdir: &str,
    artifact_sha256: &str,
    channel: Channel,
    manifest_sha256: &str,
) -> String {
    let artifact = if artifact_sha256.is_empty() {
        manifest_sha256
    } else {
        artifact_sha256
    };
    sha256_bytes(
        format!(
            "scourge-pin@1|{repo}|{commit}|{subdir}|{artifact}|{channel}|{manifest_sha256}"
        )
        .as_bytes(),
    )
}

/// A pin as reported to the owner: what was resolved, without the lock's
/// bookkeeping fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinFacts {
    pub repo: String,
    pub subdir: String,
    pub requested_ref: String,
    pub commit: String,
    pub manifest_sha256: String,
    pub bundle_sha256: String,
    /// Numeric-plus-prerelease manifest version (`1.2.1dev`), empty when the
    /// earlier commit's manifest is not available.
    pub manifest_version: String,
    /// `version+short-commit`; display only, never compared for identity.
    pub display_version: String,
    pub pin_id: String,
}

impl PinFacts {
    fn from_pin(locked: &LockedSource, manifest_version: Option<&str>) -> Result<PinFacts> {
        locked.identity()?;
        let version = manifest_version.unwrap_or("").to_string();
        Ok(PinFacts {
            repo: locked.repo.clone(),
            subdir: if locked.subdir.is_empty() {
                crate::index::ROOT.to_string()
            } else {
                locked.subdir.clone()
            },
            requested_ref: locked.requested_ref.to_string(),
            commit: locked.resolved_commit.clone(),
            manifest_sha256: locked.manifest_sha256.clone(),
            bundle_sha256: locked.bundle_sha256.clone(),
            display_version: if version.is_empty() {
                String::new()
            } else {
                display_version(&version, &locked.resolved_commit)?
            },
            manifest_version: version,
            pin_id: pin_id(locked)?,
        })
    }

    fn from_observed(entry: &IndexEntry, observed: &Observed) -> Result<PinFacts> {
        let locked = LockedSource {
            id: entry.id.clone(),
            repo: entry.repo.clone(),
            subdir: entry.subdir().to_string(),
            requested_ref: entry.source_ref.clone(),
            resolved_commit: observed.commit.clone(),
            channel: entry.channel,
            manifest_sha256: observed.manifest_sha256.clone(),
            bundle_sha256: observed.artifact_sha256.clone(),
            asset: match entry.asset_identity() {
                Some(identity) => identity?.asset,
                None => String::new(),
            },
            pin_id: String::new(),
            fetched_at: 0,
        };
        Ok(PinFacts {
            repo: entry.repo.clone(),
            subdir: entry.subdir().to_string(),
            requested_ref: entry.source_ref.to_string(),
            commit: observed.commit.clone(),
            manifest_sha256: observed.manifest_sha256.clone(),
            bundle_sha256: observed.artifact_sha256.clone(),
            manifest_version: observed.manifest_version.clone(),
            display_version: display_version(&observed.manifest_version, &observed.commit)?,
            pin_id: pin_id(&locked)?,
        })
    }
}

/// What a fetch observed for one source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub commit: String,
    pub manifest_sha256: String,
    pub manifest_version: String,
    /// Verified artifact digest; required for a release asset, empty otherwise.
    pub artifact_sha256: String,
    /// Whether the previously pinned commit is an ancestor of `commit`. `None`
    /// means unknown (a shallow stage); `check_source` treats unknown as a
    /// rewrite, which needs fresh approval.
    pub ancestry: Option<bool>,
}

impl Observed {
    /// Observe a commit: the manifest digest comes from the commit's blob, and
    /// the version from the manifest itself.
    pub fn new(
        entry: &IndexEntry,
        commit: &str,
        manifest: &[u8],
        artifact_sha256: Option<&str>,
        ancestry: Option<bool>,
    ) -> Result<Observed> {
        if !is_full_commit(commit) {
            bail!("commit: `{commit}` is not a full 40-hex commit");
        }
        let version = manifest_version(manifest).with_context(|| format!("manifest: {}", entry.id))?;
        let is_asset = entry.source_ref.kind == RefKind::Asset;
        match (is_asset, artifact_sha256) {
            (true, None) => bail!(
                "asset-digest: `{}` is a release asset but its artifact was not verified",
                entry.id
            ),
            (_, Some(digest)) => validate_sha256(digest)
                .with_context(|| format!("asset `{}` artifact digest", entry.id))?,
            (false, None) => {}
        }
        Ok(Observed {
            commit: commit.to_string(),
            manifest_sha256: sha256_bytes(manifest),
            manifest_version: version,
            artifact_sha256: artifact_sha256.unwrap_or("").to_string(),
            ancestry,
        })
    }
}

/// Manifest version (`version` field), validated by the package-version
/// grammar. A manifest without a usable version is not a source.
pub fn manifest_version(manifest: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct VersionProbe {
        version: String,
    }
    let probe: VersionProbe = serde_json::from_slice(manifest)
        .map_err(|error| anyhow::anyhow!("not a manifest document: {error}"))?;
    crate::manifest::validate_package_version(&probe.version)
        .with_context(|| format!("version `{}`", probe.version))?;
    Ok(probe.version)
}

/// What a check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckKind {
    /// Nothing pinned yet: a first pin for this repository.
    FirstPin,
    /// Same manifest version, different commit. An update.
    SameVersionNewCommit,
    /// Different commit and a different manifest version.
    VersionAdvanced,
    /// A tag now peels to a different commit. Requires fresh approval.
    TagMoved,
    /// A branch no longer descends from the pinned commit. Requires fresh
    /// approval.
    BranchRewritten,
    /// Same commit, different artifact bytes (a release asset re-upload).
    AssetReuploaded,
    /// Same commit, different manifest bytes. Requires fresh approval.
    ManifestRewritten,
    /// The same commit, the same digests: nothing to do.
    NoChange,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckKind::FirstPin => "first-pin",
            CheckKind::SameVersionNewCommit => "same-version-new-commit",
            CheckKind::VersionAdvanced => "version-advanced",
            CheckKind::TagMoved => "tag-moved",
            CheckKind::BranchRewritten => "branch-rewritten",
            CheckKind::AssetReuploaded => "asset-reuploaded",
            CheckKind::ManifestRewritten => "manifest-rewritten",
            CheckKind::NoChange => "no-change",
        }
    }

    /// Is there a new pin to install?
    pub fn is_update(self) -> bool {
        !matches!(self, CheckKind::NoChange | CheckKind::FirstPin)
    }

    /// A moved tag or a rewritten branch is reported on its own and needs
    /// fresh approval: the same name now means different bytes.
    pub fn requires_approval(self) -> bool {
        matches!(
            self,
            CheckKind::TagMoved | CheckKind::BranchRewritten | CheckKind::ManifestRewritten
        )
    }
}

/// The result of comparing a resolved source with the pin it would replace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCheck {
    pub id: String,
    pub channel: Channel,
    pub kind: CheckKind,
    /// True when the manifest version did not move although the commit did.
    pub same_manifest_version: bool,
    pub requires_approval: bool,
    pub previous: Option<PinFacts>,
    pub current: PinFacts,
    pub previous_pin_id: Option<String>,
    pub pin_id: String,
    /// One line for the owner; never claims more than was observed.
    pub summary: String,
}

/// Classify one source resolution against the pin it would replace.
///
/// Order is deliberate: a moved tag, a rewritten branch and a rewritten
/// manifest are reported before the version split, and the commit is checked
/// before the artifact digest, so a branch that kept its manifest version is
/// still an update.
pub fn check_source(
    entry: &IndexEntry,
    observed: &Observed,
    previous: Option<(&LockedSource, Option<&str>)>,
) -> Result<SourceCheck> {
    let current = PinFacts::from_observed(entry, observed)?;
    let (previous_facts, previous_pin_id) = match previous {
        Some((locked, version)) => {
            let facts = PinFacts::from_pin(locked, version)?;
            let id = pin_id(locked)?;
            (Some(facts), Some(id))
        }
        None => (None, None),
    };
    let short = short_commit(&observed.commit)?;
    let (kind, same_version) = match previous {
        None => (CheckKind::FirstPin, false),
        Some((locked, previous_version)) => {
            let same_version = previous_version.map(|v| v == observed.manifest_version);
            // Only a check of the *same* requested ref can be a force-move or
            // a rewrite; a re-pin to another ref is compared by content.
            let same_ref = locked.requested_ref == entry.source_ref;
            let kind = if locked.resolved_commit != observed.commit {
                match entry.source_ref.kind {
                    RefKind::Tag | RefKind::Asset if same_ref => CheckKind::TagMoved,
                    RefKind::Branch if same_ref => match observed.ancestry {
                        Some(true) => match same_version {
                            Some(true) => CheckKind::SameVersionNewCommit,
                            _ => CheckKind::VersionAdvanced,
                        },
                        // Unknown ancestry means the stage could not prove a
                        // fast-forward; ask, never assume.
                        Some(false) | None => CheckKind::BranchRewritten,
                    },
                    _ => match same_version {
                        Some(true) => CheckKind::SameVersionNewCommit,
                        _ => CheckKind::VersionAdvanced,
                    },
                }
            } else if locked.manifest_sha256 != observed.manifest_sha256
                || lock_subdir(locked) != entry.subdir()
            {
                CheckKind::ManifestRewritten
            } else if !observed.artifact_sha256.is_empty()
                && locked.bundle_sha256 != observed.artifact_sha256
            {
                CheckKind::AssetReuploaded
            } else {
                CheckKind::NoChange
            };
            (kind, same_version.unwrap_or(false))
        }
    };
    let summary = match (kind, previous) {
        (_, None) => format!(
            "{} {}: first pin from {} at {short} ({})",
            entry.id, entry.channel, entry.repo, current.display_version
        ),
        (CheckKind::NoChange, _) => format!(
            "{} {}: no change at {short} ({})",
            entry.id, entry.channel, current.display_version
        ),
        (CheckKind::SameVersionNewCommit, Some((locked, _))) => format!(
            "{} {}: same version {}, new commit {} -> {short}; update available",
            entry.id,
            entry.channel,
            observed.manifest_version,
            short_commit(&locked.resolved_commit)?
        ),
        (CheckKind::VersionAdvanced, Some(_)) => {
            let before = previous_facts
                .as_ref()
                .map(|f| f.manifest_version.clone())
                .unwrap_or_default();
            format!(
                "{} {}: version {before} -> {} at commit {short}; update available",
                entry.id, entry.channel, observed.manifest_version
            )
        }
        (CheckKind::TagMoved, Some((locked, _))) => format!(
            "{} {}: tag {} force-moved {} -> {short}; requires fresh approval (--approve)",
            entry.id,
            entry.channel,
            entry.source_ref.name,
            short_commit(&locked.resolved_commit)?
        ),
        (CheckKind::BranchRewritten, Some((locked, _))) => format!(
            "{} {}: branch {} was rewritten, {} is not a proven ancestor of {short}; \
             requires fresh approval (--approve)",
            entry.id,
            entry.channel,
            entry.source_ref.name,
            short_commit(&locked.resolved_commit)?
        ),
        (CheckKind::ManifestRewritten, Some((locked, _))) => format!(
            "{} {}: manifest rewritten at commit {short} (was {}); requires fresh approval \
             (--approve)",
            entry.id,
            entry.channel,
            short_commit(&locked.resolved_commit)?
        ),
        (CheckKind::AssetReuploaded, Some(_)) => {
            let before = previous_facts
                .as_ref()
                .map(|f| short_digest(&f.bundle_sha256))
                .unwrap_or_default();
            format!(
                "{} {}: release asset re-uploaded (sha256 {before} -> {}); update available",
                entry.id,
                entry.channel,
                short_digest(&observed.artifact_sha256)
            )
        }
        (CheckKind::FirstPin, _) => format!(
            "{} {}: first pin from {} at {short} ({})",
            entry.id, entry.channel, entry.repo, current.display_version
        ),
    };
    let pin_id = current.pin_id.clone();
    Ok(SourceCheck {
        id: entry.id.clone(),
        channel: entry.channel,
        kind,
        same_manifest_version: same_version,
        requires_approval: kind.requires_approval(),
        previous: previous_facts,
        current,
        previous_pin_id,
        pin_id,
        summary,
    })
}

fn lock_subdir(locked: &LockedSource) -> &str {
    if locked.subdir.is_empty() {
        crate::index::ROOT
    } else {
        &locked.subdir
    }
}

fn short_digest(digest: &str) -> String {
    if digest.len() >= 12 {
        digest[..12].to_string()
    } else {
        digest.to_string()
    }
}

/// One committed pin change, with the pin it replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinChange {
    pub previous: Option<LockedSource>,
    pub previous_pin_id: Option<String>,
    pub pin: LockedSource,
    pub pin_id: String,
}

/// Compare-and-swap one pin in `sources.lock`.
///
/// `expected` is the pin id the caller last saw:
///
/// * `Some(id)` — the file must currently hold exactly that pin,
/// * `None` — the file must currently hold no pin for this `(id, channel)`.
///
/// The lock is re-read under an exclusive advisory lock after the caller's
/// fetch, so a pin written while the fetch was running is reported as
/// `pin-conflict:` and nothing is overwritten. There is no last-writer-wins
/// path.
pub fn commit_pin(
    lock_path: &Path,
    guard_path: &Path,
    pin: LockedSource,
    expected: Option<&str>,
) -> Result<PinChange> {
    pin.validate()?;
    let computed = pin_id(&pin)?;
    let _guard = crate::util::exclusive_lock(guard_path)
        .with_context(|| format!("cannot take the source lock {}", guard_path.display()))?;
    let mut lock = SourceLock::load(lock_path)?;
    let current = lock.get(&pin.id, pin.channel);
    let current_id = match current {
        Some(entry) => Some(pin_id(entry)?),
        None => None,
    };
    match (expected, current_id.as_deref()) {
        (None, None) => {}
        (None, Some(found)) => bail!(
            "pin-conflict: `{}` is already pinned as {found} in channel {}; pass \
             --expected-pin {found} (nothing was written)",
            pin.id,
            pin.channel
        ),
        (Some(want), Some(found)) if want == found => {}
        (Some(want), Some(found)) => bail!(
            "pin-conflict: `{}` in channel {} is pinned as {found}, not {want}; nothing was \
             written",
            pin.id,
            pin.channel
        ),
        (Some(want), None) => bail!(
            "pin-conflict: `{}` has no pin in channel {}, but {want} was expected; nothing was \
             written",
            pin.id,
            pin.channel
        ),
    }
    let previous = lock.upsert(pin.clone())?;
    lock.save(lock_path)?;
    Ok(PinChange {
        previous,
        previous_pin_id: current_id,
        pin,
        pin_id: computed,
    })
}

/// Where an installed package came from: the pin the bytes were fetched as.
///
/// This is the only place a plan or a receipt learns about a repository. It is
/// filled in by the manager from `sources.lock` ([`provenance_for_bundle`]),
/// never from the bundle: manifest parsing rejects unknown fields, so an
/// unsigned bundle cannot name a repository it did not come from.
///
/// Every field is a fact the lock already holds. `subdir` is carried so the pin
/// id can be recomputed from the record itself, which is what catches a
/// hand-edited receipt ([`SourceProvenance::validate`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceProvenance {
    pub repo: String,
    /// Repository subdirectory holding the package (`.` for the root).
    pub subdir: String,
    /// The discovery ref exactly as it was asked for (`tag:v1.2.1`).
    pub requested_ref: String,
    /// The same ref's kind, stated separately so neither half can drift.
    pub kind: RefKind,
    /// Full 40-hex commit the ref resolved to.
    pub commit: String,
    pub channel: Channel,
    /// Digest of the manifest document.
    pub manifest_sha256: String,
    /// Digest of the artifact bytes (the release asset's sha256). Empty for a
    /// checkout, whose artifact *is* its manifest; use
    /// [`SourceProvenance::artifact_sha256`] for the effective digest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bundle_sha256: String,
    /// The pin this record means, recomputable from the fields above.
    pub pin_id: String,
}

impl SourceProvenance {
    /// Provenance of one lock pin. The pin's own id is verified first, so a
    /// record copied onto another package still names the bytes it describes.
    pub fn from_pin(locked: &LockedSource) -> Result<SourceProvenance> {
        let provenance = SourceProvenance {
            repo: locked.repo.clone(),
            subdir: lock_subdir(locked).to_string(),
            requested_ref: locked.requested_ref.to_string(),
            kind: locked.requested_ref.kind,
            commit: locked.resolved_commit.clone(),
            channel: locked.channel,
            manifest_sha256: locked.manifest_sha256.clone(),
            bundle_sha256: locked.bundle_sha256.clone(),
            pin_id: pin_id(locked)?,
        };
        provenance.validate()?;
        Ok(provenance)
    }

    /// Digest that names the installed bytes: the artifact digest when the
    /// source is a release asset, otherwise the manifest digest.
    pub fn artifact_sha256(&self) -> &str {
        if self.bundle_sha256.is_empty() {
            &self.manifest_sha256
        } else {
            &self.bundle_sha256
        }
    }

    /// The trust fact a warning is built from. `first_install` only selects
    /// the wording: an unsigned install from a repository carries the
    /// `repo-trust` H1 whether or not this repository was pinned before.
    pub fn trust_fact(&self, first_install: bool) -> crate::warnings::SourceTrustFact {
        crate::warnings::SourceTrustFact {
            repo: self.repo.clone(),
            commit: self.commit.clone(),
            artifact_sha256: self.artifact_sha256().to_string(),
            first_install,
        }
    }

    /// Check the record against itself: the ref halves must agree, the commit
    /// and digests must be well formed, and `pin_id` must be the digest of
    /// exactly these fields.
    pub fn validate(&self) -> Result<()> {
        validate_repo(&self.repo)?;
        validate_subdir(if self.subdir.is_empty() {
            crate::index::ROOT
        } else {
            &self.subdir
        })?;
        let requested = SourceRef::parse(&self.requested_ref)?;
        if requested.kind != self.kind {
            bail!(
                "provenance: requested ref `{}` is a {} ref, but the record says {}",
                self.requested_ref,
                requested.kind,
                self.kind
            );
        }
        if !is_full_commit(&self.commit) {
            bail!(
                "provenance: commit `{}` is not a full 40-hex commit",
                self.commit
            );
        }
        validate_sha256(&self.manifest_sha256).context("provenance: manifest digest")?;
        if !self.bundle_sha256.is_empty() {
            validate_sha256(&self.bundle_sha256).context("provenance: artifact digest")?;
        }
        if self.pin_id.is_empty() {
            bail!("provenance: pin id is empty");
        }
        let expected = pin_digest(
            &self.repo,
            &self.commit,
            if self.subdir.is_empty() {
                crate::index::ROOT
            } else {
                &self.subdir
            },
            &self.bundle_sha256,
            self.channel,
            &self.manifest_sha256,
        );
        if expected != self.pin_id {
            bail!(
                "provenance: pin id `{}` does not name these fields (they hash to `{expected}`)",
                self.pin_id
            );
        }
        Ok(())
    }
}

impl fmt::Display for SourceProvenance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} at {} (pin {})",
            self.repo,
            self.requested_ref,
            short_commit(&self.commit).unwrap_or(&self.commit),
            &self.pin_id[..12.min(self.pin_id.len())]
        )
    }
}

/// Bind one bundle to the pin for `(id, channel)`: the manager's whole source
/// side of an install.
///
/// The bundle's manifest digest must be the digest the pin recorded, so a
/// checkout that moved after the pin cannot be installed under the old
/// provenance. A release asset is different by construction — the asset is
/// packed from the repository and its manifest is not the commit's manifest
/// blob — so for one the binding digest is its artifact digest instead:
/// `bundle_artifact_sha256` must name the bytes being installed, and the pin
/// must record the same digest. Callers pass the digest they computed from
/// the bundle itself ([`crate::manifest::Bundle::artifact_sha256`]), never a
/// value they were handed.
pub fn provenance_for_bundle(
    lock_path: &Path,
    id: &str,
    channel: Channel,
    bundle_manifest_sha256: &str,
    bundle_artifact_sha256: Option<&str>,
) -> Result<SourceProvenance> {
    let lock = SourceLock::load(lock_path)?;
    let pin = lock.get(id, channel).ok_or_else(|| {
        anyhow::anyhow!(
            "pin-missing: `{id}` has no {channel} pin in {}; run `source switch {id}` \
             (or `source check {id}`) first",
            lock_path.display()
        )
    })?;
    let provenance = SourceProvenance::from_pin(pin)?;
    if provenance.kind == RefKind::Asset {
        let artifact = bundle_artifact_sha256.ok_or_else(|| {
            anyhow::anyhow!(
                "asset-digest: the {channel} pin for `{id}` is a release asset, but the artifact \
                 digest of this bundle was not supplied; refusing to attribute these bytes to \
                 pin `{}`",
                provenance.pin_id
            )
        })?;
        if artifact != provenance.bundle_sha256 {
            bail!(
                "pin-mismatch: the {channel} pin for `{id}` records asset artifact {} at commit \
                 {}, but this bundle's artifact is {artifact}; re-run `source switch {id}` for \
                 the bytes you are installing",
                provenance.bundle_sha256,
                provenance.commit
            );
        }
    } else if provenance.manifest_sha256 != bundle_manifest_sha256 {
        bail!(
            "pin-mismatch: the {channel} pin for `{id}` records manifest {} at commit {}, but this \
             bundle's manifest is {bundle_manifest_sha256}; re-run `source switch {id}` for the \
             bytes you are installing",
            provenance.manifest_sha256,
            provenance.commit
        );
    }
    Ok(provenance)
}

/// Schema of one `audit/sources.jsonl` provenance line.
pub const PROVENANCE_SCHEMA: u32 = 1;

/// Provenance of one pin change: what was asked for, what was resolved, which
/// pin it moved from, which tool did it and under what consent. Digests and
/// commits, never credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinProvenance {
    pub schema: u32,
    pub id: String,
    pub channel: Channel,
    pub repo: String,
    pub subdir: String,
    pub requested_ref: String,
    pub resolved_commit: String,
    pub manifest_sha256: String,
    pub bundle_sha256: String,
    pub pin_id: String,
    /// Empty when this was the first pin for the channel.
    #[serde(default)]
    pub previous_pin_id: String,
    /// The pin id the writer was asked to expect; empty means "expect none".
    #[serde(default)]
    pub expected_pin_id: String,
    pub check: String,
    /// `unsigned:repo-trust` for a first pin from a new repository, otherwise
    /// the reason no trust decision was needed.
    pub trust: String,
    pub allow_unsigned: bool,
    pub offline: bool,
    pub mode: String,
    pub tool: String,
    pub tool_version: String,
    pub at: u64,
}

impl PinProvenance {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        check: &SourceCheck,
        change: &PinChange,
        expected: Option<&str>,
        trust: &str,
        allow_unsigned: bool,
        offline: bool,
        mode: &str,
    ) -> PinProvenance {
        PinProvenance {
            schema: PROVENANCE_SCHEMA,
            id: change.pin.id.clone(),
            channel: change.pin.channel,
            repo: change.pin.repo.clone(),
            subdir: if change.pin.subdir.is_empty() {
                crate::index::ROOT.to_string()
            } else {
                change.pin.subdir.clone()
            },
            requested_ref: change.pin.requested_ref.to_string(),
            resolved_commit: change.pin.resolved_commit.clone(),
            manifest_sha256: change.pin.manifest_sha256.clone(),
            bundle_sha256: change.pin.bundle_sha256.clone(),
            pin_id: change.pin_id.clone(),
            previous_pin_id: change.previous_pin_id.clone().unwrap_or_default(),
            expected_pin_id: expected.unwrap_or("").to_string(),
            check: check.kind.as_str().to_string(),
            trust: trust.to_string(),
            allow_unsigned,
            offline,
            mode: mode.to_string(),
            tool: "scourge-pkg".to_string(),
            tool_version: crate::PLATFORM_VERSION.to_string(),
            at: now_epoch(),
        }
    }
}

/// Append one provenance line to the audit trail.
pub fn record_provenance(path: &Path, record: &PinProvenance) -> Result<()> {
    let line = serde_json::to_string(record)?;
    crate::util::append_bounded(path, &line, 4 * 1024 * 1024)
        .with_context(|| format!("cannot append to {}", path.display()))
}

fn deserialize_source_ref<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<SourceRef, D::Error> {
    let text = String::deserialize(deserializer)?;
    SourceRef::parse(&text).map_err(serde::de::Error::custom)
}

/// Observations for one source resolution, plus the staging mode it came from.
struct Observation {
    resolved: ResolvedSource,
    observed: Observed,
    /// Manifest version at the previously pinned commit, when it is still
    /// reachable. Unknown is reported as unknown, never guessed.
    previous_version: Option<String>,
    mode: crate::fetch::FetchMode,
    warnings: Vec<String>,
}

fn observe_source(
    entry: &IndexEntry,
    previous: Option<&LockedSource>,
    opts: &crate::fetch::FetchOptions,
) -> Result<Observation> {
    let staged = crate::fetch::stage(entry, opts)?;
    let mode = staged.mode;
    let warnings = staged.warnings.clone();
    let resolved = crate::fetch::resolve(&staged, entry)?;
    let manifest = crate::fetch::manifest_bytes(&staged, opts, entry, &resolved.commit)?;
    let artifact = if entry.source_ref.kind == RefKind::Asset {
        let asset = entry.asset.as_ref().ok_or_else(|| {
            anyhow::anyhow!("asset: `{}` is a release asset without an asset block", entry.id)
        })?;
        let bytes = crate::fetch::asset_bytes(entry, opts, &asset.sha256)?;
        Some(sha256_bytes(&bytes))
    } else {
        None
    };
    let ancestry = match (entry.source_ref.kind, previous) {
        (RefKind::Branch, Some(prev)) if prev.resolved_commit != resolved.commit => {
            crate::fetch::ancestor_known(&staged, opts, &prev.resolved_commit, &resolved.commit)?
        }
        _ => None,
    };
    let observed =
        Observed::new(entry, &resolved.commit, &manifest, artifact.as_deref(), ancestry)?;
    let previous_version = match previous {
        Some(prev) => crate::fetch::manifest_bytes(&staged, opts, entry, &prev.resolved_commit)
            .ok()
            .and_then(|bytes| manifest_version(&bytes).ok()),
        None => None,
    };
    Ok(Observation {
        resolved,
        observed,
        previous_version,
        mode,
        warnings,
    })
}

/// The result of `source check`: a report, never a write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckOutcome {
    pub check: SourceCheck,
    /// No pin for this repository exists yet: installing this source is a
    /// first install and carries the `repo-trust` H1.
    pub first_install: bool,
    /// How the source was staged (`local`, `network` or `cache`).
    pub mode: String,
    /// Non-fatal fetch notes (a cache copy that could not be retained).
    pub warnings: Vec<String>,
}

/// Fetch and classify one source without writing anything.
pub fn check_pin(
    lock: &SourceLock,
    entry: &IndexEntry,
    opts: &crate::fetch::FetchOptions,
) -> Result<CheckOutcome> {
    let previous = lock.get(&entry.id, entry.channel).cloned();
    let first_install = !lock.sources.iter().any(|pin| pin.repo == entry.repo);
    let observation = observe_source(entry, previous.as_ref(), opts)?;
    let check = check_source(
        entry,
        &observation.observed,
        previous
            .as_ref()
            .map(|pin| (pin, observation.previous_version.as_deref())),
    )?;
    Ok(CheckOutcome {
        check,
        first_install,
        mode: observation.mode.as_str().to_string(),
        warnings: observation.warnings,
    })
}

/// One `source switch` or `source reset` request.
#[derive(Debug, Clone)]
pub struct PinRequest<'a> {
    pub entry: &'a IndexEntry,
    /// The ref to pin: the index default for `reset`, or the owner's `--ref`.
    pub source_ref: SourceRef,
    pub opts: &'a crate::fetch::FetchOptions,
    /// The pin the caller last saw. `None` means "the lock must hold no pin
    /// here"; a caller that wants the current pin passes its id.
    pub expected_pin: Option<String>,
    pub allow_unsigned: bool,
    pub approve: bool,
}

/// A committed pin change.
#[derive(Debug, Clone, Serialize)]
pub struct PinOutcome {
    pub check: SourceCheck,
    pub previous_pin_id: Option<String>,
    pub pin_id: String,
    /// True when the pin was the first for this repository.
    pub first_install: bool,
    /// The `repo-trust` H1 shown (and consented to) on a first pin.
    pub h1: Option<crate::warnings::PlanWarning>,
    pub trust: String,
    pub mode: String,
    pub warnings: Vec<String>,
}

/// Fetch, verify, classify and — only then — compare-and-swap one pin.
///
/// Nothing is written before the fetch resolves, the manifest is read from the
/// resolved commit and (for an asset) the artifact digest verifies. A moved
/// tag, a rewritten branch or a rewritten manifest needs `approve`; a first
/// pin from an unknown repository needs `allow_unsigned`.
pub fn switch_pin(
    lock_path: &Path,
    guard_path: &Path,
    provenance_path: &Path,
    request: PinRequest<'_>,
) -> Result<PinOutcome> {
    let asset_entry = request.entry.asset.is_some();
    if asset_entry != (request.source_ref.kind == RefKind::Asset) {
        bail!(
            "ref: `{}` is {} release-asset source; --ref may change the release name, not \
             whether the source is an asset",
            request.entry.id,
            if asset_entry { "a" } else { "not a" }
        );
    }
    let mut entry = request.entry.clone();
    entry.source_ref = request.source_ref.clone();
    Index::new(vec![entry.clone()]).validate()?;

    let lock = SourceLock::load(lock_path)?;
    let previous = lock.get(&entry.id, entry.channel).cloned();
    let first_install = !lock.sources.iter().any(|pin| pin.repo == entry.repo);

    // Fail a stale expectation before the fetch, not after it: a caller that
    // lost the race has nothing to learn from a network round trip. The same
    // comparison is repeated inside `commit_pin` under the advisory lock.
    let current_pin_id = match previous.as_ref() {
        Some(pin) => Some(pin_id(pin)?),
        None => None,
    };
    match (request.expected_pin.as_deref(), current_pin_id.as_deref()) {
        (None, None) => {}
        (Some(want), Some(found)) if want == found => {}
        (None, Some(found)) => bail!(
            "pin-conflict: `{}` is already pinned as {found} in channel {}; pass \
             --expected-pin {found} (nothing was written)",
            entry.id,
            entry.channel
        ),
        (Some(want), Some(found)) => bail!(
            "pin-conflict: `{}` in channel {} is pinned as {found}, not {want}; nothing was \
             written",
            entry.id,
            entry.channel
        ),
        (Some(want), None) => bail!(
            "pin-conflict: `{}` has no pin in channel {}, but {want} was expected; nothing was \
             written",
            entry.id,
            entry.channel
        ),
    }

    let observation = observe_source(&entry, previous.as_ref(), request.opts)?;
    let check = check_source(
        &entry,
        &observation.observed,
        previous
            .as_ref()
            .map(|pin| (pin, observation.previous_version.as_deref())),
    )?;

    let trust_digest = if observation.observed.artifact_sha256.is_empty() {
        observation.observed.manifest_sha256.clone()
    } else {
        observation.observed.artifact_sha256.clone()
    };
    let h1 = if first_install {
        crate::warnings::repo_trust_h1(&crate::warnings::SourceTrustFact {
            repo: entry.repo.clone(),
            commit: observation.observed.commit.clone(),
            artifact_sha256: trust_digest,
            first_install: true,
        })
    } else {
        None
    };
    if let Some(warning) = &h1 {
        if !request.allow_unsigned {
            bail!(
                "repo-trust (H1 {}): {} Nothing was pinned; pass --allow-unsigned to accept \
                 this repository and commit.",
                warning.id,
                warning.body
            );
        }
    }
    if check.requires_approval && !request.approve {
        bail!("approval-required: {}; nothing was pinned", check.summary);
    }

    let artifact = if observation.observed.artifact_sha256.is_empty() {
        None
    } else {
        Some(observation.observed.artifact_sha256.as_str())
    };
    let pin = lock_entry(
        &entry,
        &observation.resolved,
        &observation.observed.manifest_sha256,
        artifact,
    )?;
    let change = commit_pin(
        lock_path,
        guard_path,
        pin,
        request.expected_pin.as_deref(),
    )?;
    let trust = if first_install {
        "unsigned:repo-trust".to_string()
    } else {
        "unchanged".to_string()
    };
    let provenance = PinProvenance::new(
        &check,
        &change,
        request.expected_pin.as_deref(),
        &trust,
        request.allow_unsigned,
        request.opts.offline,
        observation.mode.as_str(),
    );
    record_provenance(provenance_path, &provenance)?;
    Ok(PinOutcome {
        check,
        previous_pin_id: change.previous_pin_id,
        pin_id: change.pin_id,
        first_install,
        h1,
        trust,
        mode: observation.mode.as_str().to_string(),
        warnings: observation.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{DEFAULT_MANIFEST, ROOT};

    fn entry() -> IndexEntry {
        IndexEntry {
            id: "wifi".into(),
            repo: "https://example.invalid/scourge/wifi".into(),
            path: "packages/wifi".into(),
            manifest: DEFAULT_MANIFEST.into(),
            channel: Channel::Dev,
            source_ref: SourceRef::new(RefKind::Branch, "main"),
            asset: None,
        }
    }

    fn locked(commit: &str, digest: &str) -> LockedSource {
        LockedSource {
            id: "wifi".into(),
            repo: "https://example.invalid/scourge/wifi".into(),
            subdir: "packages/wifi".into(),
            requested_ref: SourceRef::new(RefKind::Branch, "main"),
            resolved_commit: commit.into(),
            channel: Channel::Dev,
            manifest_sha256: digest.into(),
            bundle_sha256: String::new(),
            asset: String::new(),
            pin_id: String::new(),
            fetched_at: 1_760_000_000,
        }
    }

    fn unique(prefix: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-sources-{prefix}-{}-{}-{}",
            std::process::id(),
            now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn display_version_appends_the_short_commit() {
        let commit = "abc1234def567890123456789012345678901234";
        assert_eq!(
            display_version("1.2.1dev", commit).unwrap(),
            "1.2.1dev+abc1234"
        );
        assert_eq!(display_version("1.2.1", commit).unwrap(), "1.2.1+abc1234");
        assert_eq!(
            display_version("1.2.1-rc1", commit).unwrap(),
            "1.2.1-rc1+abc1234"
        );
        // Existing build metadata is replaced, never doubled.
        assert_eq!(
            display_version("1.2.1+1111111", commit).unwrap(),
            "1.2.1+abc1234"
        );
        assert!(display_version("1.2.1-alpha", commit).is_err());
        assert!(display_version("1.2.1", "abc1234").is_err());
        assert_eq!(display_version_core("1.2.1dev").unwrap(), vec![1, 2, 1]);
    }

    #[test]
    fn same_manifest_version_new_commit_is_a_distinct_identity() {
        let older = "0123456789abcdef0123456789abcdef01234567";
        let newer = "fedcba9876543210fedcba9876543210fedcba98";
        let entry = entry();
        let first = SourceIdentity::new(&entry, older, &"a".repeat(64), None).unwrap();
        let second = SourceIdentity::new(&entry, newer, &"a".repeat(64), None).unwrap();
        assert_ne!(first, second);
        assert_ne!(first.key(), second.key());
        assert_eq!(update_kind(&first, &second), UpdateKind::CommitChanged);
        // The display versions differ too, but identity never relies on them.
        assert_ne!(
            display_version("1.2.1dev", older).unwrap(),
            display_version("1.2.1dev", newer).unwrap()
        );
        // Same commit, same digest: nothing moved.
        assert_eq!(update_kind(&first, &first), UpdateKind::Same);
        // Same commit, new digest: the tree was rewritten.
        let rewritten = SourceIdentity::new(&entry, older, &"b".repeat(64), None).unwrap();
        assert_eq!(
            update_kind(&first, &rewritten),
            UpdateKind::ArtifactChanged
        );
        assert!(SourceIdentity::new(&entry, "abc1234", &"a".repeat(64), None).is_err());
    }

    #[test]
    fn lock_round_trips_and_keeps_one_pin_per_channel() {
        let root = unique("lock");
        let path = root.join("sources.lock");
        let mut lock = SourceLock::default();
        assert!(SourceLock::load(&path).unwrap().sources.is_empty());
        let commit = "0123456789abcdef0123456789abcdef01234567";
        assert!(lock.upsert(locked(commit, &"a".repeat(64))).unwrap().is_none());
        let mut stable = locked(commit, &"a".repeat(64));
        stable.channel = Channel::Stable;
        stable.requested_ref = SourceRef::new(RefKind::Tag, "v1.0.0");
        lock.upsert(stable).unwrap();
        let newer = "fedcba9876543210fedcba9876543210fedcba98";
        let replaced = lock.upsert(locked(newer, &"b".repeat(64))).unwrap();
        assert_eq!(replaced.unwrap().resolved_commit, commit);
        lock.save(&path).unwrap();

        let loaded = SourceLock::load(&path).unwrap();
        assert_eq!(loaded, lock);
        assert_eq!(loaded.sources.len(), 2);
        assert_eq!(
            loaded.get("wifi", Channel::Dev).unwrap().resolved_commit,
            newer
        );
        assert_eq!(
            loaded
                .get("wifi", Channel::Stable)
                .unwrap()
                .requested_ref
                .to_string(),
            "tag:v1.0.0"
        );
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"requested_ref\": \"branch:main\""), "{text}");
        assert!(text.contains("\"schema\": 1"), "{text}");
        assert!(!text.contains("signature"), "{text}");

        // The write is a rename: no temp file is left behind and the next save
        // replaces the document in one step.
        let left: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(left, vec!["sources.lock".to_string()]);
        lock.sources.clear();
        lock.save(&path).unwrap();
        assert!(SourceLock::load(&path).unwrap().sources.is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn lock_rejects_bad_documents() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let lock = SourceLock {
            schema: 1,
            sources: vec![locked(commit, &"a".repeat(64))],
        };
        lock.validate().unwrap();

        let mut wrong = lock.clone();
        wrong.schema = 2;
        assert!(wrong
            .validate()
            .unwrap_err()
            .to_string()
            .starts_with("lock-schema:"));

        let mut duplicate = lock.clone();
        duplicate.sources.push(locked(commit, &"a".repeat(64)));
        assert!(duplicate
            .validate()
            .unwrap_err()
            .to_string()
            .starts_with("lock-duplicate:"));

        let mut short = lock.clone();
        short.sources[0].resolved_commit = "abc1234".into();
        assert!(short.validate().is_err());

        let mut bad_sha = lock.clone();
        bad_sha.sources[0].manifest_sha256 = "not-a-digest".into();
        assert!(bad_sha.validate().is_err());

        let mut traversal = lock.clone();
        traversal.sources[0].subdir = "../outside".into();
        assert!(traversal.validate().is_err());

        let mut unknown = lock.clone();
        unknown.schema = 1;
        unknown.sources[0].bundle_sha256 = "b".repeat(64);
        unknown.validate().unwrap();
        let text = serde_json::to_string(&unknown).unwrap();
        assert!(!text.contains("signature"));

        // A credentialed URL never reaches the lock, and the error that stops
        // it never repeats the password.
        let mut credential = lock;
        credential.sources[0].repo = "https://owner:secret@example.invalid/repo".into();
        let error = credential.validate().unwrap_err().to_string();
        assert!(error.starts_with("repo:"), "{error}");
        assert!(!error.contains("secret"), "{error}");
        let path = unique("credential").join("sources.lock");
        assert!(credential.save(&path).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn lock_entry_uses_the_resolution_and_the_manifest_digest() {
        let entry = entry();
        let resolved = ResolvedSource {
            requested: SourceRef::new(RefKind::Branch, "main"),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
        };
        let locked = lock_entry(&entry, &resolved, &"c".repeat(64), None).unwrap();
        assert_eq!(locked.subdir, "packages/wifi");
        assert_eq!(locked.requested_ref.to_string(), "branch:main");
        assert!(locked.bundle_sha256.is_empty());
        assert_eq!(locked.identity().unwrap().subdir, "packages/wifi");
        assert!(lock_entry(&entry, &resolved, "short", None).is_err());

        let root = IndexEntry {
            path: ROOT.into(),
            ..entry
        };
        let locked = lock_entry(&root, &resolved, &"c".repeat(64), None).unwrap();
        assert_eq!(locked.subdir, ROOT);
    }

    #[test]
    fn asset_digest_mismatch_refuses() {
        let asset = ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi.scpkg".into(),
            sha256: "0".repeat(64),
        };
        let error = verify_asset_digest(&asset, b"payload")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("asset-digest:"), "{error}");
        let good = ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi.scpkg".into(),
            sha256: sha256_bytes(b"payload"),
        };
        verify_asset_digest(&good, b"payload").unwrap();
        // A malformed pin is refused before the bytes are considered.
        let bad_pin = ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi.scpkg".into(),
            sha256: "xyz".into(),
        };
        assert!(verify_asset_digest(&bad_pin, b"payload").is_err());
    }

    fn asset_entry() -> IndexEntry {
        IndexEntry {
            id: "wifi".into(),
            repo: "https://example.invalid/scourge/wifi".into(),
            path: ROOT.into(),
            manifest: DEFAULT_MANIFEST.into(),
            channel: Channel::Stable,
            source_ref: SourceRef::new(RefKind::Asset, "v1.2.1"),
            asset: Some(ReleaseAsset {
                release: String::new(),
                id: "4242".into(),
                name: "wifi-1.2.1.scpkg".into(),
                sha256: "c".repeat(64),
            }),
        }
    }

    #[test]
    fn asset_identity_carries_release_asset_and_artifact_digest() {
        let entry = asset_entry();
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let manifest_digest = "a".repeat(64);
        let artifact = sha256_bytes(b"asset bytes one");
        let identity =
            SourceIdentity::new(&entry, commit, &manifest_digest, Some(&artifact)).unwrap();
        assert_eq!(identity.release, "v1.2.1");
        assert_eq!(identity.asset, "4242");
        assert_eq!(identity.bundle_sha256, artifact);
        assert_ne!(identity.bundle_sha256, identity.manifest_sha256);
        assert!(identity.key().contains(&identity.bundle_sha256));
        assert!(identity.key().contains("v1.2.1:4242"));

        // The same manifest bytes under a new asset upload are a new source.
        let replaced = sha256_bytes(b"asset bytes two");
        let next = SourceIdentity::new(&entry, commit, &manifest_digest, Some(&replaced)).unwrap();
        assert_eq!(next.manifest_sha256, identity.manifest_sha256);
        assert_eq!(update_kind(&identity, &next), UpdateKind::ArtifactChanged);
        assert_eq!(update_kind(&identity, &identity), UpdateKind::Same);

        // A missing artifact digest is refused for an asset source.
        let error = SourceIdentity::new(&entry, commit, &manifest_digest, None)
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("asset-digest:"), "{error}");
        assert!(SourceIdentity::new(&entry, commit, &manifest_digest, Some("abc"))
            .is_err());
    }

    #[test]
    fn asset_lock_requires_the_artifact_digest() {
        let entry = asset_entry();
        let resolved = ResolvedSource {
            requested: SourceRef::new(RefKind::Asset, "v1.2.1"),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
        };
        let manifest_digest = "a".repeat(64);
        let artifact = sha256_bytes(b"asset bytes one");

        let error = lock_entry(&entry, &resolved, &manifest_digest, None)
            .unwrap_err()
            .to_string();
        assert!(error.starts_with("asset-digest:"), "{error}");

        let pinned = lock_entry(&entry, &resolved, &manifest_digest, Some(&artifact)).unwrap();
        assert_eq!(pinned.bundle_sha256, artifact);
        assert_eq!(pinned.manifest_sha256, manifest_digest);
        assert_eq!(pinned.asset, "4242");
        let identity = pinned.identity().unwrap();
        assert_eq!(identity.release, "v1.2.1");
        assert_eq!(identity.asset, "4242");
        assert_eq!(identity.bundle_sha256, artifact);

        // A lock entry that names an asset but drops the digest is invalid.
        let mut broken = pinned.clone();
        broken.bundle_sha256 = String::new();
        let error = broken.identity().unwrap_err().to_string();
        assert!(error.starts_with("asset-digest:"), "{error}");

        // An asset id on a non-asset pin is refused rather than ignored.
        let mut stray = locked(
            "0123456789abcdef0123456789abcdef01234567",
            &manifest_digest,
        );
        stray.asset = "4242".into();
        assert!(stray.validate().is_err());
    }

    #[test]
    fn missing_repo_is_an_error_not_a_fallback() {
        let missing = std::env::temp_dir().join("scourge-sources-not-a-repo");
        let source_ref = SourceRef::new(RefKind::Tag, "v1.0.0");
        let error = resolve_ref(&missing, &source_ref).unwrap_err().to_string();
        assert!(error.starts_with("repo:"), "{error}");
    }
}
