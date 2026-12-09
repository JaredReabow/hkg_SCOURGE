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
    is_full_commit, validate_repo, validate_sha256, validate_subdir, Channel, IndexEntry,
    ReleaseAsset, RefKind, SourceRef,
};
use crate::manifest::{validate_package_version, PackageVersion};
use crate::util::{atomic_write, now_epoch, sha256_bytes};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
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
        fetched_at: now_epoch(),
    };
    locked.validate()?;
    Ok(locked)
}

fn serialize_source_ref<S: serde::Serializer>(
    source_ref: &SourceRef,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&source_ref.to_string())
}

fn deserialize_source_ref<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<SourceRef, D::Error> {
    let text = String::deserialize(deserializer)?;
    SourceRef::parse(&text).map_err(serde::de::Error::custom)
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
