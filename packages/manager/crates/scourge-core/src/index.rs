// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! `scourge-index@1` package index: where a package lives, how its source is
//! named, and which channel it belongs to.
//!
//! The index is *discovery only*. It never records what is installed and never
//! pins anything: installation is the `sources.lock`/receipt side. A ref kind is
//! mandatory on every entry so a resolution can never silently fall back from a
//! tag to a branch or from an asset to a tag.
//!
//! Both repository layouts are expressed with the same fields:
//!
//! * single-package repository root: `"path": "."` (also the default),
//! * multi-package repository: `"path": "packages/foo"`.

use crate::manifest::valid_id;
use crate::util::atomic_write;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Schema string carried by an index document.
pub const SCHEMA: &str = "scourge-index@1";
/// Baseline manifest file name used when an entry omits `manifest`.
pub const DEFAULT_MANIFEST: &str = "manifest.json";
/// Default repository subdirectory: the repository root itself.
pub const ROOT: &str = ".";

fn default_subdir() -> String {
    ROOT.to_string()
}

fn default_manifest() -> String {
    DEFAULT_MANIFEST.to_string()
}

/// Release channel. The pair `(id, channel)` is the index key, so one package
/// may advertise a stable and a dev source at the same time without one
/// shadowing the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Dev,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Dev => "dev",
        }
    }

    pub fn parse(value: &str) -> Result<Channel> {
        match value {
            "stable" => Ok(Channel::Stable),
            "dev" => Ok(Channel::Dev),
            other => bail!("channel: unknown channel `{other}` (want stable or dev)"),
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a source name is interpreted. The kind is always explicit; there is no
/// tag-then-branch fallback anywhere in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    Tag,
    Commit,
    Branch,
    /// A release asset attached to a tag's release.
    Asset,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RefKind::Tag => "tag",
            RefKind::Commit => "commit",
            RefKind::Branch => "branch",
            RefKind::Asset => "asset",
        }
    }

    pub fn parse(value: &str) -> Result<RefKind> {
        match value {
            "tag" => Ok(RefKind::Tag),
            "commit" => Ok(RefKind::Commit),
            "branch" => Ok(RefKind::Branch),
            "asset" => Ok(RefKind::Asset),
            other => bail!(
                "ref: unsupported ref kind `{other}` (want tag, commit, branch or asset)"
            ),
        }
    }

    /// Does this kind resolve to a tag/release, and therefore need an
    /// `asset` block for its artifact?
    pub fn is_release(self) -> bool {
        matches!(self, RefKind::Asset)
    }
}

impl fmt::Display for RefKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A named source ref. The `kind:name` spelling is shared with
/// `source add --ref <kind:name>`, so the index, the lock and the CLI all
/// parse one grammar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRef {
    pub kind: RefKind,
    pub name: String,
}

impl SourceRef {
    pub fn new(kind: RefKind, name: &str) -> SourceRef {
        SourceRef {
            kind,
            name: name.to_string(),
        }
    }

    /// Parse the `kind:name` spelling used by `--ref`.
    pub fn parse(text: &str) -> Result<SourceRef> {
        let (kind, name) = text
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("ref: `{text}` is missing the `kind:` prefix"))?;
        let source_ref = SourceRef::new(RefKind::parse(kind)?, name);
        source_ref.validate()?;
        Ok(source_ref)
    }

    /// Full ref the resolver passes to git, or `None` for a commit, which is
    /// addressed by object id instead of a ref name.
    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            bail!("ref: {} ref name is empty", self.kind);
        }
        if self.name.len() > 255 {
            bail!("ref: {} ref name is longer than 255 bytes", self.kind);
        }
        match self.kind {
            RefKind::Commit => {
                if !is_commit_id(&self.name) {
                    bail!(
                        "ref: commit `{}` is not 7-40 lowercase hex characters",
                        self.name
                    );
                }
            }
            _ => validate_ref_name(&self.name)?,
        }
        Ok(())
    }
}

impl fmt::Display for SourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind, self.name)
    }
}

/// Release asset bound to a tag's release. Its identity is
/// `(release, asset)`: the release tag and the asset id (or, when the forge id
/// is unknown, the asset name). `sha256` is the artifact digest the download
/// is verified against; it is deliberately separate from the *manifest*
/// digest the lock records as `manifest_sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseAsset {
    /// Release identity. Empty means "the entry's ref name", which is the tag
    /// for an asset entry; when set it must match that tag.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release: String,
    /// Forge asset id. Empty means "identity is the name".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    /// Artifact digest, i.e. the bytes of this asset.
    pub sha256: String,
}

/// Immutable identity of a release asset: `(release, asset)`. A re-uploaded
/// asset keeps neither half: the digest is what changes, and it is compared
/// through [`crate::source::SourceIdentity`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AssetIdentity {
    /// Release tag or release id.
    pub release: String,
    /// Asset id when the forge reports one, otherwise the asset name.
    pub asset: String,
}

impl fmt::Display for AssetIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.release, self.asset)
    }
}

impl ReleaseAsset {
    /// Identity of this asset bound to the release tag of the entry that
    /// declares it. An explicit `release` must not disagree with that tag.
    pub fn identity(&self, release_tag: &str) -> Result<AssetIdentity> {
        self.validate()?;
        if release_tag.is_empty() {
            bail!("asset: release tag is empty");
        }
        if !self.release.is_empty() && self.release != release_tag {
            bail!(
                "asset: `{}` declares release `{}` but the entry refs tag `{release_tag}`",
                self.name,
                self.release
            );
        }
        Ok(AssetIdentity {
            release: release_tag.to_string(),
            asset: if self.id.is_empty() {
                self.name.clone()
            } else {
                self.id.clone()
            },
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() || self.name.len() > 255 {
            bail!("asset: release asset name is empty or longer than 255 bytes");
        }
        if self.name.contains('/') || self.name.contains('\\') || self.name.starts_with('.') {
            bail!("asset: release asset `{}` is not a plain file name", self.name);
        }
        if self.name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        {
            bail!("asset: release asset `{}` contains whitespace", self.name);
        }
        for (what, value) in [("release", &self.release), ("id", &self.id)] {
            if value.len() > 128 {
                bail!("asset: release asset {what} is longer than 128 bytes");
            }
            if value
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '/' || c == '\\')
            {
                bail!("asset: release asset {what} `{value}` is not a plain identifier");
            }
        }
        validate_sha256(&self.sha256)
            .with_context(|| format!("asset `{}`", self.name))?;
        Ok(())
    }
}

/// One indexed package source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub id: String,
    /// Owner-supplied repository URL or local path.
    pub repo: String,
    /// Repository subdirectory holding the package. `.` is the repository
    /// root (single-package layout); `subdir` is accepted as an alias.
    #[serde(default = "default_subdir", alias = "subdir")]
    pub path: String,
    /// Manifest file name inside `path`.
    #[serde(default = "default_manifest")]
    pub manifest: String,
    pub channel: Channel,
    #[serde(rename = "ref")]
    pub source_ref: SourceRef,
    /// Present exactly when `ref.kind` is `asset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<ReleaseAsset>,
}

impl IndexEntry {
    /// Repository-relative directory of the package, normalized to `/`.
    pub fn subdir(&self) -> &str {
        if self.path.is_empty() {
            ROOT
        } else {
            &self.path
        }
    }

    /// `(release, asset)` identity for a release-asset entry.
    pub fn asset_identity(&self) -> Option<Result<AssetIdentity>> {
        let asset = self.asset.as_ref()?;
        Some(asset.identity(self.source_ref.name.as_str()))
    }

    /// Resolve the manifest path under `repo_root`, refusing to leave the
    /// checkout. Lexical only: callers resolve a checkout they just made.
    pub fn manifest_path(&self, repo_root: &Path) -> Result<PathBuf> {
        validate_subdir(self.subdir())?;
        validate_manifest_name(&self.manifest)?;
        let mut out = repo_root.to_path_buf();
        if self.subdir() != ROOT {
            for part in self.subdir().split('/') {
                out.push(part);
            }
        }
        out.push(&self.manifest);
        Ok(out)
    }

    /// Check the manifest exists in a checkout; a missing manifest is an
    /// index error, not an empty package.
    pub fn check_manifest(&self, repo_root: &Path) -> Result<PathBuf> {
        let path = self.manifest_path(repo_root)?;
        if !path.is_file() {
            bail!(
                "manifest: {} declares `{}` but it is not a file",
                self.id,
                path.display()
            );
        }
        Ok(path)
    }

    fn validate(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("id: invalid package id `{}`", self.id);
        }
        validate_repo(&self.repo)?;
        validate_subdir(self.subdir())?;
        validate_manifest_name(&self.manifest)?;
        self.source_ref.validate()?;
        match (&self.source_ref.kind, &self.asset) {
            (RefKind::Asset, None) => bail!(
                "asset: entry `{}` uses ref kind asset without an asset name and sha256",
                self.id
            ),
            (RefKind::Asset, Some(asset)) => {
                asset.identity(&self.source_ref.name)?;
            }
            (_, Some(_)) => bail!(
                "asset: entry `{}` carries an asset block but ref kind is {}",
                self.id,
                self.source_ref.kind
            ),
            (_, None) => {}
        }
        Ok(())
    }

    /// Stable identity fields used for `update` detection. Discovery is not
    /// part of identity: two different refs resolving to one commit are the
    /// same source.
    pub fn identity_fields(&self, commit: &str, manifest_sha256: &str) -> Result<()> {
        if !is_full_commit(commit) {
            bail!("commit: `{commit}` is not a full 40-hex commit");
        }
        validate_sha256(manifest_sha256)?;
        validate_repo(&self.repo)?;
        validate_subdir(self.subdir())?;
        Ok(())
    }
}

/// The package index document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub schema: String,
    pub packages: Vec<IndexEntry>,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            schema: SCHEMA.to_string(),
            packages: Vec::new(),
        }
    }
}

impl Index {
    pub fn new(packages: Vec<IndexEntry>) -> Index {
        Index {
            schema: SCHEMA.to_string(),
            packages,
        }
    }

    /// Parse and validate in one step: an unvalidated index never exists.
    pub fn from_json(text: &str) -> Result<Index> {
        let index: Index = serde_json::from_str(text)
            .map_err(|error| anyhow::anyhow!("index-field: {error}"))?;
        index.validate()?;
        Ok(index)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    /// Read the local index. A missing file is an empty index: the owner has
    /// not added a source yet.
    pub fn load(path: &Path) -> Result<Index> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Index::default())
            }
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", path.display()))
            }
        };
        Index::from_json(&text).with_context(|| format!("invalid {}", path.display()))
    }

    /// Replace the index atomically in its own directory.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        atomic_write(path, &self.to_bytes()?, 0o644, 0, 0, None)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    /// Merge entries from another document (`source add`).
    ///
    /// Re-adding an identical entry is a no-op. A conflicting entry — same
    /// `(id, channel)`, different repository or ref — is refused rather than
    /// silently replaced, so add is always commutative and never a shadowing
    /// bug.
    pub fn merge(&mut self, other: &Index) -> Result<Vec<IndexEntry>> {
        self.merge_with(other, false)
    }

    /// [`Index::merge`] with an explicit replace. Replacing an entry is how an
    /// owner records a new release-asset digest under the same `(id, channel)`;
    /// it is never the default.
    pub fn merge_with(&mut self, other: &Index, replace: bool) -> Result<Vec<IndexEntry>> {
        other.validate()?;
        let mut added = Vec::new();
        for entry in &other.packages {
            match self.get(&entry.id, entry.channel) {
                Some(existing) if existing == entry => {}
                Some(_) if replace => {
                    if let Some(slot) = self
                        .packages
                        .iter_mut()
                        .find(|slot| slot.id == entry.id && slot.channel == entry.channel)
                    {
                        *slot = entry.clone();
                    }
                    added.push(entry.clone());
                }
                Some(existing) => bail!(
                    "index-conflict: {} in channel {} is already indexed from `{}` with ref {}; \
                     remove the index file to replace it",
                    entry.id,
                    entry.channel,
                    existing.repo,
                    existing.source_ref
                ),
                None => {
                    self.packages.push(entry.clone());
                    added.push(entry.clone());
                }
            }
        }
        self.packages
            .sort_by(|left, right| (&left.id, left.channel).cmp(&(&right.id, right.channel)));
        self.validate()?;
        Ok(added)
    }

    /// Look up one source. The key is `(id, channel)`; a package with only a
    /// stable source is not silently served for a dev request.
    pub fn get(&self, id: &str, channel: Channel) -> Option<&IndexEntry> {
        self.packages
            .iter()
            .find(|entry| entry.id == id && entry.channel == channel)
    }

    /// Every source advertised for one package id.
    pub fn entries_for(&self, id: &str) -> Vec<&IndexEntry> {
        self.packages
            .iter()
            .filter(|entry| entry.id == id)
            .collect()
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA {
            bail!(
                "index-schema: unsupported index schema `{}` (want {SCHEMA})",
                self.schema
            );
        }
        let mut seen = HashSet::new();
        for entry in &self.packages {
            entry.validate()?;
            if !seen.insert((entry.id.as_str(), entry.channel)) {
                bail!(
                    "index-duplicate: {} appears twice in channel {}",
                    entry.id,
                    entry.channel
                );
            }
        }
        Ok(())
    }
}

/// A git commit id in full (40 hex) or abbreviated (7-39 hex) form.
pub fn is_commit_id(value: &str) -> bool {
    (7..=40).contains(&value.len()) && value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// A full commit id: the only form a lock or a receipt records.
pub fn is_full_commit(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

pub fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64 || !value.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        bail!("sha256: `{value}` is not 64 lowercase hex characters");
    }
    Ok(())
}

/// Repository subdirectory: `.` for the root, otherwise a relative path with
/// no empty, `.` or `..` components.
pub fn validate_subdir(value: &str) -> Result<()> {
    if value.is_empty() {
        bail!("path: repository subdirectory is empty (use `.` for the root)");
    }
    if value == ROOT {
        return Ok(());
    }
    if value.starts_with('/') {
        bail!("path: repository subdirectory `{value}` is absolute");
    }
    if value.contains('\\') {
        bail!("path: repository subdirectory `{value}` contains a backslash");
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("path: repository subdirectory `{value}` contains whitespace or control characters");
    }
    for part in value.split('/') {
        if part.is_empty() {
            bail!("path: repository subdirectory `{value}` has an empty component");
        }
        if part == "." || part == ".." {
            bail!("path: repository subdirectory `{value}` traverses with `{part}`");
        }
    }
    if value.ends_with('/') {
        bail!("path: repository subdirectory `{value}` ends with `/`");
    }
    Ok(())
}

/// Manifest file name inside the package directory: relative, `.json`, and
/// never `..`, absolute, or a directory escape.
pub fn validate_manifest_name(value: &str) -> Result<()> {
    if value.is_empty() {
        bail!("manifest: manifest file name is empty");
    }
    if value.starts_with('/') {
        bail!("manifest: `{value}` is absolute");
    }
    if value.contains('\\') {
        bail!("manifest: `{value}` contains a backslash");
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("manifest: `{value}` contains whitespace or control characters");
    }
    for part in value.split('/') {
        if part.is_empty() {
            bail!("manifest: `{value}` has an empty component");
        }
        if part == "." || part == ".." {
            bail!("manifest: `{value}` traverses with `{part}`");
        }
    }
    if !value.ends_with(".json") {
        bail!("manifest: `{value}` does not end in .json");
    }
    Ok(())
}

/// Repository URL or local path. Absolute local paths are legitimate (an owner
/// may index a checkout), so this only rejects what is unsafe or unusable.
pub fn validate_repo(value: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("repo: repository is empty");
    }
    if value.len() > 512 {
        bail!("repo: repository is longer than 512 bytes");
    }
    // No credential storage: a URL carrying a password is refused rather than
    // copied into the lock, the audit trail or an error message. Checked first,
    // because every check below echoes the value. The authority ends at `/`,
    // `?` or `#`, so a bare host with no path is still checked.
    if let Some((_, rest)) = value.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some((userinfo, _host)) = authority.rsplit_once('@') {
            if userinfo.contains(':') {
                bail!(
                    "repo: repository URL embeds credentials (user:password@); \
                     strip them and use an SSH agent or a credential helper"
                );
            }
        }
    }
    if value.starts_with('-') {
        bail!("repo: repository `{value}` starts with `-`");
    }
    if value
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        bail!("repo: repository `{value}` contains whitespace or control characters");
    }
    if value.split('/').any(|part| part == "..") {
        bail!("repo: repository `{value}` traverses with `..`");
    }
    Ok(())
}

fn validate_ref_name(name: &str) -> Result<()> {
    if name.starts_with('/') || name.ends_with('/') || name.ends_with('.') {
        bail!("ref: `{name}` must not start or end with `/` or end with `.`");
    }
    if name.starts_with('.') {
        bail!("ref: `{name}` must not start with `.`");
    }
    if name.starts_with('-') {
        bail!("ref: `{name}` must not start with `-`");
    }
    if name.contains("..") || name.contains("//") || name.contains("@{") {
        bail!("ref: `{name}` contains a forbidden sequence");
    }
    if name.ends_with(".lock") {
        bail!("ref: `{name}` must not end with `.lock`");
    }
    if name
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
    {
        bail!("ref: `{name}` contains a character git refs forbid");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, channel: Channel, kind: RefKind, name: &str) -> IndexEntry {
        IndexEntry {
            id: id.into(),
            repo: "https://example.invalid/scourge/packages".into(),
            path: ROOT.into(),
            manifest: DEFAULT_MANIFEST.into(),
            channel,
            source_ref: SourceRef::new(kind, name),
            asset: None,
        }
    }

    fn index(entries: Vec<IndexEntry>) -> Index {
        Index::new(entries)
    }

    #[test]
    fn accepts_single_root_and_multi_package_layouts() {
        let mut root = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
        root.path = ".".into();
        let mut sub = entry("tweaks-core", Channel::Dev, RefKind::Branch, "main");
        sub.path = "packages/tweaks-core".into();
        sub.repo = "https://example.invalid/scourge/tweaks".into();
        let index = index(vec![root, sub]);
        index.validate().unwrap();

        let root_path = index.packages[0].manifest_path(Path::new("/checkout")).unwrap();
        assert_eq!(root_path, PathBuf::from("/checkout/manifest.json"));
        let sub_path = index.packages[1].manifest_path(Path::new("/checkout")).unwrap();
        assert_eq!(
            sub_path,
            PathBuf::from("/checkout/packages/tweaks-core/manifest.json")
        );
    }

    #[test]
    fn subdir_alias_parses_and_serializes_as_path() {
        let text = r#"{
            "schema": "scourge-index@1",
            "packages": [{
                "id": "wifi",
                "repo": "https://example.invalid/scourge/wifi",
                "subdir": "packages/wifi",
                "channel": "stable",
                "ref": {"kind": "tag", "name": "v1.0.0"}
            }]
        }"#;
        let index = Index::from_json(text).unwrap();
        assert_eq!(index.packages[0].subdir(), "packages/wifi");
        assert_eq!(index.packages[0].manifest, DEFAULT_MANIFEST);
        let round = serde_json::to_value(&index).unwrap();
        assert!(round["packages"][0].get("subdir").is_none());
        assert_eq!(round["packages"][0]["path"], "packages/wifi");
    }

    #[test]
    fn rejects_duplicate_id_in_channel_but_allows_other_channel() {
        let mut dev = entry("wifi", Channel::Dev, RefKind::Branch, "main");
        dev.path = "packages/wifi-dev".into();
        let stable = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
        index(vec![stable.clone(), dev.clone()]).validate().unwrap();

        let dup = entry("wifi", Channel::Dev, RefKind::Tag, "v1.0.0");
        let error = index(vec![dev, dup]).validate().unwrap_err().to_string();
        assert!(error.starts_with("index-duplicate:"), "{error}");
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        for path in ["../outside", "packages/../../etc", "/etc", "packages//wifi"] {
            let mut broken = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
            broken.path = path.into();
            let error = index(vec![broken]).validate().unwrap_err().to_string();
            assert!(error.starts_with("path:"), "{path}: {error}");
        }
        let mut absolute = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
        absolute.manifest = "/etc/passwd.json".into();
        assert!(index(vec![absolute]).validate().is_err());
    }

    #[test]
    fn rejects_missing_or_unsafe_manifest() {
        for manifest in ["", "..", "../manifest.json", "manifest.txt", "a//b.json"] {
            let mut broken = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
            broken.manifest = manifest.into();
            let error = index(vec![broken]).validate().unwrap_err().to_string();
            assert!(error.starts_with("manifest:"), "{manifest}: {error}");
        }
    }

    #[test]
    fn rejects_malformed_refs() {
        for (kind, name) in [
            (RefKind::Tag, ""),
            (RefKind::Tag, "-x"),
            (RefKind::Tag, "v1..0"),
            (RefKind::Branch, "main@{1}"),
            (RefKind::Branch, "a b"),
            (RefKind::Commit, "abcdef"),
            (RefKind::Commit, "ABCDEF0"),
            (RefKind::Commit, "xyz1234"),
        ] {
            let broken = entry("wifi", Channel::Stable, kind, name);
            let error = index(vec![broken]).validate().unwrap_err().to_string();
            assert!(error.starts_with("ref:"), "{kind}:{name}: {error}");
        }
        assert!(SourceRef::parse("main").is_err());
        assert!(SourceRef::parse("head:main").is_err());
        assert_eq!(
            SourceRef::parse("branch:release/1.x").unwrap().to_string(),
            "branch:release/1.x"
        );
    }

    #[test]
    fn asset_entries_need_a_matching_asset_block() {
        let mut missing = entry("wifi", Channel::Stable, RefKind::Asset, "v1.0.0");
        missing.asset = None;
        assert!(index(vec![missing])
            .validate()
            .unwrap_err()
            .to_string()
            .starts_with("asset:"));

        let mut stray = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
        stray.asset = Some(ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi.scpkg".into(),
            sha256: "a".repeat(64),
        });
        assert!(index(vec![stray])
            .validate()
            .unwrap_err()
            .to_string()
            .starts_with("asset:"));

        let mut asset = entry("wifi", Channel::Stable, RefKind::Asset, "v1.0.0");
        asset.asset = Some(ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi-1.0.0.scpkg".into(),
            sha256: "b".repeat(64),
        });
        index(vec![asset.clone()]).validate().unwrap();
        let mut bad_digest = asset.clone();
        bad_digest.asset = Some(ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi-1.0.0.scpkg".into(),
            sha256: "XYZ".into(),
        });
        assert!(index(vec![bad_digest]).validate().is_err());

        // An asset's release identity must agree with the ref tag.
        let mut wrong_release = asset;
        wrong_release.source_ref = SourceRef::new(RefKind::Asset, "v1.0.0");
        wrong_release.asset = Some(ReleaseAsset {
            release: "v0.9.0".into(),
            id: "42".into(),
            name: "wifi-1.0.0.scpkg".into(),
            sha256: "b".repeat(64),
        });
        let error = index(vec![wrong_release])
            .validate()
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not match") || error.contains("declares release"), "{error}");
    }

    #[test]
    fn asset_identity_is_release_and_asset_not_just_the_name() {
        let mut asset_entry = entry("wifi", Channel::Stable, RefKind::Asset, "v1.0.0");
        asset_entry.asset = Some(ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: "wifi-1.0.0.scpkg".into(),
            sha256: "b".repeat(64),
        });
        let identity = asset_entry.asset_identity().unwrap().unwrap();
        assert_eq!(identity.release, "v1.0.0");
        assert_eq!(identity.asset, "wifi-1.0.0.scpkg");
        assert_eq!(identity.to_string(), "v1.0.0:wifi-1.0.0.scpkg");

        // The forge asset id is the identity when it is known, so a renamed
        // re-upload is still the same asset slot.
        asset_entry.asset.as_mut().unwrap().id = "4242".into();
        let with_id = asset_entry.asset_identity().unwrap().unwrap();
        assert_eq!(with_id.asset, "4242");
        assert_ne!(with_id, identity);

        // A second release is a different identity for the same file name.
        let mut other = asset_entry.clone();
        other.source_ref = SourceRef::new(RefKind::Asset, "v1.1.0");
        other.asset.as_mut().unwrap().release = "v1.1.0".into();
        assert_ne!(
            other.asset_identity().unwrap().unwrap(),
            asset_entry.asset_identity().unwrap().unwrap()
        );

        // Non-asset entries have no asset identity.
        assert!(entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0")
            .asset_identity()
            .is_none());
    }

    #[test]
    fn rejects_unsupported_fields_and_schema() {
        let text = r#"{
            "schema": "scourge-index@1",
            "packages": [{
                "id": "wifi",
                "repo": "https://example.invalid/scourge/wifi",
                "channel": "stable",
                "ref": {"kind": "tag", "name": "v1.0.0"},
                "trusted": true
            }]
        }"#;
        let error = Index::from_json(text).unwrap_err().to_string();
        assert!(error.starts_with("index-field:"), "{error}");

        let mut wrong = Index::default();
        wrong.schema = "scourge-index@2".into();
        assert!(wrong
            .validate()
            .unwrap_err()
            .to_string()
            .starts_with("index-schema:"));

        assert!(Index::from_json(
            r#"{"schema": "scourge-index@1", "packages": [], "extra": 1}"#
        )
        .is_err());
    }

    #[test]
    fn rejects_unknown_channel_and_ref_kind() {
        let channel = r#"{"schema": "scourge-index@1", "packages": [{
            "id": "wifi", "repo": "https://example.invalid/a",
            "channel": "beta", "ref": {"kind": "tag", "name": "v1"}}]}"#;
        assert!(Index::from_json(channel).is_err());
        let kind = r#"{"schema": "scourge-index@1", "packages": [{
            "id": "wifi", "repo": "https://example.invalid/a",
            "channel": "stable", "ref": {"kind": "sha", "name": "v1"}}]}"#;
        assert!(Index::from_json(kind).is_err());
    }

    #[test]
    fn repo_must_not_embed_credentials() {
        for repo in [
            "https://owner:secret@example.invalid",
            "https://owner:secret@example.invalid:443",
            "https://owner:secret@example.invalid?x=1",
            "https://owner:secret@example.invalid/scourge/wifi",
            "https://owner:secret@example.invalid#frag",
            "ssh://owner:secret@example.invalid:22/scourge/wifi",
        ] {
            let mut broken = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
            broken.repo = repo.into();
            let error = index(vec![broken]).validate().unwrap_err().to_string();
            assert!(error.starts_with("repo:"), "{repo}: {error}");
            assert!(!error.contains("secret"), "the URL leaked into the error: {error}");
        }
        for repo in [
            "https://example.invalid/scourge/wifi",
            "https://example.invalid",
            "https://example.invalid?x=1",
            "ssh://git@example.invalid/scourge/wifi",
            "git@example.invalid:scourge/wifi",
            "/srv/git/scourge-wifi",
        ] {
            let mut good = entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0");
            good.repo = repo.into();
            index(vec![good])
                .validate()
                .unwrap_or_else(|error| panic!("{repo} must be accepted: {error}"));
        }
    }

    #[test]
    fn lookups_are_channel_scoped() {
        let index = index(vec![entry("wifi", Channel::Stable, RefKind::Tag, "v1.0.0")]);
        assert!(index.get("wifi", Channel::Stable).is_some());
        assert!(index.get("wifi", Channel::Dev).is_none());
        assert_eq!(index.entries_for("wifi").len(), 1);
        assert!(index.entries_for("wifi-dev").is_empty());
    }
}
