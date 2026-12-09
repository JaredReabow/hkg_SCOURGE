// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Source resolution against real, temporary git repositories.
//!
//! Everything here goes through the public API a CLI would use: an index
//! document, a checkout, and a `sources.lock`.

use scourge_core::index::{
    Channel, Index, IndexEntry, RefKind, ReleaseAsset, SourceRef, DEFAULT_MANIFEST, ROOT,
};
use scourge_core::source::{
    display_version, lock_entry, resolve_ref, short_commit, update_kind, verify_asset_digest,
    ResolvedSource, SourceIdentity, SourceLock, UpdateKind,
};
use scourge_core::util::sha256_bytes;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(prefix: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!(
            "scourge-sources-{prefix}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        Scratch { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=SCOURGE Test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "tag.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
        .output()
        .unwrap_or_else(|error| panic!("cannot run git {args:?}: {error}"));
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo(scratch: &Scratch, name: &str) -> PathBuf {
    let repo = scratch.path(name);
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    repo
}

/// Write `relative` and commit it, returning the full commit id.
fn commit_file(repo: &Path, relative: &str, contents: &str, message: &str) -> String {
    let path = repo.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
    git(repo, &["rev-parse", "HEAD"])
}

fn manifest(id: &str, version: &str) -> String {
    format!("{{\n  \"schema\": 1,\n  \"id\": \"{id}\",\n  \"version\": \"{version}\"\n}}\n")
}

fn entry(id: &str, repo: &Path, path: &str, source_ref: SourceRef) -> IndexEntry {
    IndexEntry {
        id: id.into(),
        repo: repo.display().to_string(),
        path: path.into(),
        manifest: DEFAULT_MANIFEST.into(),
        channel: Channel::Stable,
        source_ref,
        asset: None,
    }
}

#[test]
fn single_root_and_multi_package_layouts_resolve() {
    let scratch = Scratch::new("layouts");
    let single = init_repo(&scratch, "single");
    let single_commit = commit_file(
        &single,
        "manifest.json",
        &manifest("wifi", "1.2.1dev"),
        "wifi at the repository root",
    );
    git(&single, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);

    let multi = init_repo(&scratch, "multi");
    commit_file(&multi, "README.md", "multi\n", "repo skeleton");
    let multi_commit = commit_file(
        &multi,
        "packages/tweaks-core/manifest.json",
        &manifest("tweaks-core", "0.1.0"),
        "tweaks-core in a subdirectory",
    );

    let index = Index::new(vec![
        entry(
            "wifi",
            &single,
            ROOT,
            SourceRef::new(RefKind::Tag, "v1.2.1"),
        ),
        entry(
            "tweaks-core",
            &multi,
            "packages/tweaks-core",
            SourceRef::new(RefKind::Branch, "main"),
        ),
    ]);
    index.validate().unwrap();

    let root_entry = &index.packages[0];
    assert_eq!(root_entry.subdir(), ROOT);
    let root_manifest = root_entry.check_manifest(&single).unwrap();
    assert_eq!(root_manifest, single.join("manifest.json"));
    let tagged = resolve_ref(&single, &root_entry.source_ref).unwrap();
    assert_eq!(tagged.commit, single_commit);
    assert_eq!(tagged.commit.len(), 40);

    let sub_entry = &index.packages[1];
    assert_eq!(sub_entry.subdir(), "packages/tweaks-core");
    let sub_manifest = sub_entry.check_manifest(&multi).unwrap();
    assert_eq!(
        sub_manifest,
        multi.join("packages/tweaks-core/manifest.json")
    );
    let branch = resolve_ref(&multi, &sub_entry.source_ref).unwrap();
    assert_eq!(branch.commit, multi_commit);

    // The digest each entry reports is the manifest it would stage.
    let digest = sha256_bytes(&fs::read(&sub_manifest).unwrap());
    let identity = SourceIdentity::new(sub_entry, &branch.commit, &digest, None).unwrap();
    assert_eq!(identity.subdir, "packages/tweaks-core");
    assert_eq!(identity.commit, multi_commit);
    // A package directory without its manifest is an index error.
    fs::remove_file(&sub_manifest).unwrap();
    assert!(sub_entry.check_manifest(&multi).is_err());
}

#[test]
fn tag_peels_to_a_commit_and_branch_commit_and_asset_resolve() {
    let scratch = Scratch::new("kinds");
    let repo = init_repo(&scratch, "repo");
    commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1dev"), "first");
    git(&repo, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);
    let tagged_commit = git(&repo, &["rev-parse", "HEAD"]);
    // An annotated tag has its own object id; the resolver must peel it.
    let tag_object = git(&repo, &["rev-parse", "refs/tags/v1.2.1"]);
    assert_ne!(tag_object, tagged_commit);

    let tag = resolve_ref(&repo, &SourceRef::new(RefKind::Tag, "v1.2.1")).unwrap();
    assert_eq!(tag.commit, tagged_commit);
    assert_eq!(short_commit(&tag.commit).unwrap(), &tagged_commit[..7]);

    let branch = resolve_ref(&repo, &SourceRef::new(RefKind::Branch, "main")).unwrap();
    assert_eq!(branch.commit, tagged_commit);

    let by_commit = resolve_ref(&repo, &SourceRef::new(RefKind::Commit, &tagged_commit[..12]))
        .unwrap();
    assert_eq!(by_commit.commit, tagged_commit);

    // A release asset resolves the same commit; its digest is verified after
    // download and a mismatch is refused.
    let artifact = b"pretend .scpkg bytes";
    let asset_ref = SourceRef::new(RefKind::Asset, "v1.2.1");
    let asset = ReleaseAsset {
        release: String::new(),
        id: String::new(),
        name: "wifi-1.2.1.scpkg".into(),
        sha256: sha256_bytes(artifact),
    };
    let resolved = resolve_ref(&repo, &asset_ref).unwrap();
    assert_eq!(resolved.commit, tagged_commit);
    verify_asset_digest(&asset, artifact).unwrap();
    let wrong = ReleaseAsset {
        release: String::new(),
        id: String::new(),
        name: asset.name.clone(),
        sha256: "0".repeat(64),
    };
    assert!(verify_asset_digest(&wrong, artifact)
        .unwrap_err()
        .to_string()
        .starts_with("asset-digest:"));

    // No kind fallback: a tag that does not exist fails even though a branch
    // of the same name could have been guessed.
    let guess = SourceRef::new(RefKind::Tag, "main");
    assert!(resolve_ref(&repo, &guess)
        .unwrap_err()
        .to_string()
        .starts_with("ref-missing:"));
    let missing_branch = SourceRef::new(RefKind::Branch, "does-not-exist");
    assert!(resolve_ref(&repo, &missing_branch).is_err());
}

#[test]
fn same_manifest_version_and_new_branch_commit_is_a_new_source() {
    let scratch = Scratch::new("identity");
    let repo = init_repo(&scratch, "repo");
    let first = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1dev"), "first");
    let source_ref = SourceRef::new(RefKind::Branch, "main");
    let entry = entry("wifi", &repo, ROOT, source_ref.clone());

    let resolved_first = resolve_ref(&repo, &source_ref).unwrap();
    let first_bytes = fs::read(repo.join("manifest.json")).unwrap();
    let first_digest = sha256_bytes(&first_bytes);
    let identity_first =
        SourceIdentity::new(&entry, &resolved_first.commit, &first_digest, None).unwrap();

    // A new commit that does not touch the manifest version.
    let second = commit_file(&repo, "README.md", "docs\n", "unrelated change");
    assert_ne!(first, second);
    let resolved_second = resolve_ref(&repo, &source_ref).unwrap();
    assert_eq!(resolved_second.commit, second);
    let second_digest = sha256_bytes(&first_bytes);
    let identity_second =
        SourceIdentity::new(&entry, &resolved_second.commit, &second_digest, None).unwrap();

    assert_eq!(first_digest, second_digest);
    assert_ne!(identity_first, identity_second);
    assert_eq!(
        update_kind(&identity_first, &identity_second),
        UpdateKind::CommitChanged
    );
    assert_eq!(
        display_version("1.2.1dev", &first).unwrap(),
        format!("1.2.1dev+{}", &first[..7])
    );
    assert_eq!(
        display_version("1.2.1dev", &second).unwrap(),
        format!("1.2.1dev+{}", &second[..7])
    );
    assert_ne!(
        display_version("1.2.1dev", &first).unwrap(),
        display_version("1.2.1dev", &second).unwrap()
    );
    // Resolving the same ref twice is stable, and a pinned commit keeps
    // resolving after the branch moves on.
    assert_eq!(resolve_ref(&repo, &source_ref).unwrap(), resolved_second);
    let pinned = SourceRef::new(RefKind::Commit, &first);
    assert_eq!(resolve_ref(&repo, &pinned).unwrap().commit, first);
}

#[test]
fn a_replaced_asset_under_the_same_tag_is_an_update() {
    let scratch = Scratch::new("asset");
    let repo = init_repo(&scratch, "repo");
    let commit = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);
    let asset_ref = SourceRef::new(RefKind::Asset, "v1.2.1");
    let resolved = resolve_ref(&repo, &asset_ref).unwrap();
    assert_eq!(resolved.commit, commit);

    let manifest_digest = sha256_bytes(&fs::read(repo.join("manifest.json")).unwrap());
    let entry = IndexEntry {
        channel: Channel::Stable,
        source_ref: asset_ref.clone(),
        asset: Some(ReleaseAsset {
            release: String::new(),
            id: "4242".into(),
            name: "wifi-1.2.1.scpkg".into(),
            sha256: sha256_bytes(b"first upload"),
        }),
        ..entry("wifi", &repo, ROOT, asset_ref)
    };
    let first = lock_entry(
        &entry,
        &resolved,
        &manifest_digest,
        Some(&sha256_bytes(b"first upload")),
    )
    .unwrap();
    let second = lock_entry(
        &entry,
        &resolved,
        &manifest_digest,
        Some(&sha256_bytes(b"second upload")),
    )
    .unwrap();
    assert_eq!(first.resolved_commit, second.resolved_commit);
    assert_eq!(first.manifest_sha256, second.manifest_sha256);
    assert_ne!(first.bundle_sha256, second.bundle_sha256);
    assert_eq!(
        update_kind(&first.identity().unwrap(), &second.identity().unwrap()),
        UpdateKind::ArtifactChanged
    );
    // The lock persists the artifact digest next to the manifest digest and
    // the asset identity, and refuses a pin without the digest.
    let path = scratch.path("state/sources.lock");
    let mut lock = SourceLock::default();
    lock.upsert(first.clone()).unwrap();
    lock.save(&path).unwrap();
    let loaded = SourceLock::load(&path).unwrap();
    let pinned = loaded.get("wifi", Channel::Stable).unwrap();
    assert_eq!(pinned.bundle_sha256, first.bundle_sha256);
    assert_eq!(pinned.manifest_sha256, manifest_digest);
    assert_eq!(pinned.asset, "4242");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(&first.bundle_sha256), "{text}");
    assert!(text.contains("\"asset\": \"4242\""), "{text}");

    assert!(lock_entry(&entry, &resolved, &manifest_digest, None).is_err());
    let mut dropped = first;
    dropped.bundle_sha256 = String::new();
    assert!(dropped.identity().is_err());
}

#[test]
fn a_moved_tag_is_visible_as_a_new_resolution() {
    let scratch = Scratch::new("moved");
    let repo = init_repo(&scratch, "repo");
    let first = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "v1.2.1"]);
    let source_ref = SourceRef::new(RefKind::Tag, "v1.2.1");
    assert_eq!(resolve_ref(&repo, &source_ref).unwrap().commit, first);

    let second = commit_file(
        &repo,
        "manifest.json",
        &manifest("wifi", "1.2.1")
            .replace("\"version\"", "\"description\": \"moved\", \"version\""),
        "second",
    );
    git(&repo, &["tag", "-f", "v1.2.1"]);
    let moved = resolve_ref(&repo, &source_ref).unwrap();
    assert_eq!(moved.commit, second);
    assert_ne!(moved.commit, first);
}

#[test]
fn sources_lock_round_trips_a_real_resolution() {
    let scratch = Scratch::new("lock");
    let repo = init_repo(&scratch, "repo");
    let commit = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1dev"), "first");
    git(&repo, &["tag", "v1.2.1"]);
    let source_ref = SourceRef::new(RefKind::Tag, "v1.2.1");
    let resolved: ResolvedSource = resolve_ref(&repo, &source_ref).unwrap();
    let index_entry = IndexEntry {
        channel: Channel::Dev,
        ..entry("wifi", &repo, ROOT, source_ref)
    };
    let digest = sha256_bytes(&fs::read(repo.join("manifest.json")).unwrap());

    let path = scratch.path("state/sources.lock");
    let mut lock = SourceLock::load(&path).unwrap();
    assert!(lock.sources.is_empty());
    let pinned = lock_entry(&index_entry, &resolved, &digest, None).unwrap();
    assert_eq!(pinned.resolved_commit, commit);
    lock.upsert(pinned).unwrap();
    lock.save(&path).unwrap();
    assert!(path.parent().unwrap().is_dir());

    let loaded = SourceLock::load(&path).unwrap();
    let pinned = loaded.get("wifi", Channel::Dev).unwrap();
    assert_eq!(pinned.resolved_commit, commit);
    assert_eq!(pinned.manifest_sha256, digest);
    assert_eq!(pinned.requested_ref.to_string(), "tag:v1.2.1");
    assert_eq!(pinned.fetched_at > 0, true);
    assert_eq!(pinned.identity().unwrap().commit, commit);
    // No signing or trust material is part of the lock.
    let text = fs::read_to_string(&path).unwrap();
    for absent in ["signature", "public_key", "trusted", "signer"] {
        assert!(!text.contains(absent), "{absent} must not appear: {text}");
    }
}
