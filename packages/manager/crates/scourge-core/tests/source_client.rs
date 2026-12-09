// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The source client: add, check, switch and reset against real temporary git
//! repositories, plus the update, approval, compare-and-swap and offline
//! rules.
//!
//! Every repository here is a throwaway under the system temporary directory.
//! Nothing reaches the network: local paths are staged in place, and a network
//! source is exercised only through the cache, which is exactly what
//! `--offline` is allowed to do.

use scourge_core::fetch::{self, FetchOptions};
use scourge_core::index::{
    Channel, Index, IndexEntry, RefKind, ReleaseAsset, SourceRef, DEFAULT_MANIFEST, ROOT,
};
use scourge_core::source::{
    self, CheckKind, PinRequest, SourceLock, PROVENANCE_SCHEMA,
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
            "scourge-source-client-{prefix}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("state")).unwrap();
        Scratch { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn lock(&self) -> PathBuf {
        self.state().join("sources.lock")
    }

    fn guard(&self) -> PathBuf {
        self.state().join("sources.lock.flock")
    }

    fn provenance(&self) -> PathBuf {
        self.state().join("sources.jsonl")
    }

    fn cache(&self) -> PathBuf {
        self.state().join("sources").join("cache")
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

fn entry(id: &str, repo: &Path, channel: Channel, source_ref: SourceRef) -> IndexEntry {
    IndexEntry {
        id: id.into(),
        repo: repo.display().to_string(),
        path: ROOT.into(),
        manifest: DEFAULT_MANIFEST.into(),
        channel,
        source_ref,
        asset: None,
    }
}

fn asset_entry(
    id: &str,
    repo: &Path,
    release: &str,
    asset_name: &str,
    sha256: &str,
) -> IndexEntry {
    IndexEntry {
        id: id.into(),
        repo: repo.display().to_string(),
        path: ROOT.into(),
        manifest: DEFAULT_MANIFEST.into(),
        channel: Channel::Stable,
        source_ref: SourceRef::new(RefKind::Asset, release),
        asset: Some(ReleaseAsset {
            release: String::new(),
            id: String::new(),
            name: asset_name.into(),
            sha256: sha256.into(),
        }),
    }
}

fn options(scratch: &Scratch, offline: bool) -> FetchOptions {
    FetchOptions {
        offline,
        cache: Some(scratch.cache()),
        timeout_secs: 60,
        ..FetchOptions::default()
    }
}

struct Pin<'a> {
    entry: &'a IndexEntry,
    source_ref: SourceRef,
    expected: Option<String>,
    allow_unsigned: bool,
    approve: bool,
    offline: bool,
    media: Option<PathBuf>,
}

impl<'a> Pin<'a> {
    fn new(entry: &'a IndexEntry, source_ref: SourceRef) -> Pin<'a> {
        Pin {
            entry,
            source_ref,
            expected: None,
            allow_unsigned: false,
            approve: false,
            offline: false,
            media: None,
        }
    }

    fn allow_unsigned(mut self) -> Pin<'a> {
        self.allow_unsigned = true;
        self
    }

    fn approve(mut self) -> Pin<'a> {
        self.approve = true;
        self
    }

    fn expected(mut self, pin: &str) -> Pin<'a> {
        self.expected = Some(pin.to_string());
        self
    }

    fn offline(mut self) -> Pin<'a> {
        self.offline = true;
        self
    }

    fn media(mut self, dir: &Path) -> Pin<'a> {
        self.media = Some(dir.to_path_buf());
        self
    }

    fn run(self, scratch: &Scratch) -> anyhow::Result<source::PinOutcome> {
        let mut opts = options(scratch, self.offline);
        opts.media = self.media.clone();
        source::switch_pin(
            &scratch.lock(),
            &scratch.guard(),
            &scratch.provenance(),
            PinRequest {
                entry: self.entry,
                source_ref: self.source_ref,
                opts: &opts,
                expected_pin: self.expected,
                allow_unsigned: self.allow_unsigned,
                approve: self.approve,
            },
        )
    }
}

fn check(scratch: &Scratch, entry: &IndexEntry, offline: bool) -> source::CheckOutcome {
    check_with_media(scratch, entry, offline, None)
}

fn check_with_media(
    scratch: &Scratch,
    entry: &IndexEntry,
    offline: bool,
    media: Option<&Path>,
) -> source::CheckOutcome {
    let lock = SourceLock::load(&scratch.lock()).unwrap();
    let mut opts = options(scratch, offline);
    opts.media = media.map(|path| path.to_path_buf());
    source::check_pin(&lock, entry, &opts).unwrap()
}

fn lock_text(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.lock()).unwrap_or_default()
}

fn provenance_lines(scratch: &Scratch) -> Vec<serde_json::Value> {
    fs::read_to_string(scratch.provenance())
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn add_check_switch_and_reset_round_trip() {
    let scratch = Scratch::new("round-trip");
    let repo = init_repo(&scratch, "wifi");
    let first = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);

    let stable = entry(
        "wifi",
        &repo,
        Channel::Stable,
        SourceRef::new(RefKind::Tag, "v1.2.1"),
    );
    let dev = entry(
        "wifi",
        &repo,
        Channel::Dev,
        SourceRef::new(RefKind::Branch, "main"),
    );

    // `source add`: an index document is discovered, not trusted, and a second
    // add of the same entry is a no-op while a conflicting one is refused.
    let index_path = scratch.state().join("index.json");
    let mut index = Index::load(&index_path).unwrap();
    assert!(index.packages.is_empty());
    let added = index
        .merge(&Index::new(vec![stable.clone(), dev.clone()]))
        .unwrap();
    assert_eq!(added.len(), 2);
    index.save(&index_path).unwrap();
    let loaded = Index::load(&index_path).unwrap();
    assert_eq!(loaded.get("wifi", Channel::Dev).unwrap(), &dev);
    assert!(index.merge(&Index::new(vec![dev.clone()])).unwrap().is_empty());
    let mut conflicting = dev.clone();
    conflicting.repo = "/elsewhere".into();
    let error = index
        .merge(&Index::new(vec![conflicting.clone()]))
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("index-conflict:"), "{error}");
    // ...unless the owner says so.
    index
        .merge_with(&Index::new(vec![conflicting.clone()]), true)
        .unwrap();
    assert_eq!(index.get("wifi", Channel::Dev).unwrap(), &conflicting);
    index
        .merge_with(&Index::new(vec![dev.clone()]), true)
        .unwrap();

    // A first check sees a first pin and asks for the repo-trust consent.
    let outcome = check(&scratch, &dev, false);
    assert_eq!(outcome.check.kind, CheckKind::FirstPin);
    assert!(outcome.first_install);
    assert!(outcome.check.summary.contains("first pin"), "{}", outcome.check.summary);
    let error = Pin::new(&dev, dev.source_ref.clone())
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("repo-trust (H1"), "{error}");
    assert!(error.contains("--allow-unsigned"), "{error}");
    assert!(!scratch.lock().exists(), "a refused pin writes nothing");
    assert!(provenance_lines(&scratch).is_empty());

    // With the consent, the pin is written together with its provenance.
    let outcome = Pin::new(&dev, dev.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    assert!(outcome.first_install);
    assert_eq!(outcome.trust, "unsigned:repo-trust");
    assert_eq!(outcome.check.kind, CheckKind::FirstPin);
    let h1 = outcome.h1.expect("the first pin carries the repo-trust H1");
    assert_eq!(h1.family, "repo-trust");
    assert!(h1.h1 && h1.accept_required);
    assert!(h1.body.contains(&repo.display().to_string()));
    assert!(h1.body.contains(&first));
    assert!(h1.body.contains(&outcome.check.current.manifest_sha256));
    assert_eq!(outcome.check.current.commit, first);

    let lock = SourceLock::load(&scratch.lock()).unwrap();
    let pin = lock.get("wifi", Channel::Dev).unwrap().clone();
    assert_eq!(pin.resolved_commit, first);
    assert_eq!(pin.requested_ref.to_string(), "branch:main");
    assert_eq!(pin.pin_id, source::pin_id(&pin).unwrap());
    assert!(lock_text(&scratch).contains(&pin.pin_id), "the pin id is recorded");

    let provenance = provenance_lines(&scratch);
    assert_eq!(provenance.len(), 1);
    assert_eq!(provenance[0]["schema"].as_u64(), Some(PROVENANCE_SCHEMA as u64));
    assert_eq!(provenance[0]["check"], "first-pin");
    assert_eq!(provenance[0]["trust"], "unsigned:repo-trust");
    assert_eq!(provenance[0]["allow_unsigned"].as_bool(), Some(true));
    assert_eq!(provenance[0]["tool"], "scourge-pkg");
    assert_eq!(provenance[0]["resolved_commit"], first);
    assert_eq!(provenance[0]["requested_ref"], "branch:main");

    // Nothing moved: no change, and a re-pin with the current expectation
    // succeeds without inventing a new pin id.
    let outcome = check(&scratch, &dev, false);
    assert_eq!(outcome.check.kind, CheckKind::NoChange);
    assert!(!outcome.check.requires_approval);
    let same = Pin::new(&dev, dev.source_ref.clone())
        .expected(&pin.pin_id)
        .run(&scratch)
        .unwrap();
    assert_eq!(same.check.kind, CheckKind::NoChange);
    assert_eq!(same.pin_id, pin.pin_id);
    assert_eq!(provenance_lines(&scratch).len(), 2);

    // `source switch --ref tag:v1.2.1` moves the *dev* pin to a tag ref at the
    // same commit; the repository is already known, so no H1 is needed.
    let switched = Pin::new(&dev, SourceRef::new(RefKind::Tag, "v1.2.1"))
        .expected(&same.pin_id)
        .run(&scratch)
        .unwrap();
    assert_eq!(switched.check.kind, CheckKind::NoChange);
    assert!(!switched.first_install);
    assert_eq!(switched.trust, "unchanged");
    assert!(switched.h1.is_none());
    assert_eq!(switched.check.current.requested_ref, "tag:v1.2.1");

    // `source reset` returns to the index default for that channel.
    let reset = Pin::new(&dev, dev.source_ref.clone())
        .expected(&switched.pin_id)
        .run(&scratch)
        .unwrap();
    assert_eq!(reset.check.kind, CheckKind::NoChange);
    assert_eq!(reset.check.current.requested_ref, "branch:main");

    // The stable channel is a separate pin in the same lock.
    Pin::new(&stable, stable.source_ref.clone())
        .run(&scratch)
        .unwrap();
    let lock = SourceLock::load(&scratch.lock()).unwrap();
    assert_eq!(lock.sources.len(), 2);
    assert_eq!(
        lock.get("wifi", Channel::Stable).unwrap().resolved_commit,
        first
    );
    assert_eq!(lock.get("wifi", Channel::Dev).unwrap().resolved_commit, first);
}

#[test]
fn a_branch_that_kept_its_version_is_an_update() {
    let scratch = Scratch::new("branch-advance");
    let repo = init_repo(&scratch, "tweaks");
    let first = commit_file(&repo, "manifest.json", &manifest("tweaks", "1.2.1dev"), "first");
    let dev = entry(
        "tweaks",
        &repo,
        Channel::Dev,
        SourceRef::new(RefKind::Branch, "main"),
    );
    let pinned = Pin::new(&dev, dev.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    assert_eq!(pinned.check.current.commit, first);

    // An unrelated commit on the branch: same manifest, same version.
    let second = commit_file(&repo, "README.md", "docs\n", "unrelated change");
    assert_ne!(first, second);
    let outcome = check(&scratch, &dev, false);
    assert_eq!(outcome.check.kind, CheckKind::SameVersionNewCommit);
    assert!(outcome.check.same_manifest_version);
    assert!(outcome.check.kind.is_update());
    assert!(!outcome.check.requires_approval, "a fast-forward needs no approval");
    assert_eq!(outcome.check.current.commit, second);
    assert_eq!(outcome.check.current.manifest_version, "1.2.1dev");
    assert_eq!(
        outcome.check.current.manifest_sha256,
        outcome.check.previous.as_ref().unwrap().manifest_sha256,
        "the manifest itself did not change"
    );
    assert!(
        outcome.check.summary.contains("same version 1.2.1dev"),
        "{}",
        outcome.check.summary
    );
    assert!(outcome.check.summary.contains("update available"));

    // The update is pinned by a compare-and-swap on the old pin.
    let updated = Pin::new(&dev, dev.source_ref.clone())
        .expected(&pinned.pin_id)
        .run(&scratch)
        .unwrap();
    assert_eq!(updated.check.kind, CheckKind::SameVersionNewCommit);
    assert_ne!(updated.pin_id, pinned.pin_id);
    assert_eq!(updated.previous_pin_id.as_deref(), Some(pinned.pin_id.as_str()));
    let lock = SourceLock::load(&scratch.lock()).unwrap();
    assert_eq!(
        lock.get("tweaks", Channel::Dev).unwrap().resolved_commit,
        second
    );

    // A version bump is reported as such, not as a same-version update.
    let third = commit_file(&repo, "manifest.json", &manifest("tweaks", "1.2.2"), "bump");
    let outcome = check(&scratch, &dev, false);
    assert_eq!(outcome.check.kind, CheckKind::VersionAdvanced);
    assert!(!outcome.check.same_manifest_version);
    assert_eq!(outcome.check.current.commit, third);
    assert!(
        outcome.check.summary.contains("version 1.2.1dev -> 1.2.2"),
        "{}",
        outcome.check.summary
    );
}

#[test]
fn a_force_moved_tag_needs_fresh_approval_and_writes_nothing_without_it() {
    let scratch = Scratch::new("tag-move");
    let repo = init_repo(&scratch, "wifi");
    let first = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);
    let stable = entry(
        "wifi",
        &repo,
        Channel::Stable,
        SourceRef::new(RefKind::Tag, "v1.2.1"),
    );
    let pinned = Pin::new(&stable, stable.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    assert_eq!(pinned.check.current.commit, first);

    let second = commit_file(
        &repo,
        "manifest.json",
        &manifest("wifi", "1.2.1").replace("\"version\"", "\"note\": \"moved\", \"version\""),
        "second",
    );
    git(&repo, &["tag", "-f", "v1.2.1"]);
    let outcome = check(&scratch, &stable, false);
    assert_eq!(outcome.check.kind, CheckKind::TagMoved);
    assert!(outcome.check.requires_approval);
    assert!(outcome.check.summary.contains("force-moved"), "{}", outcome.check.summary);
    assert!(outcome.check.summary.contains("--approve"));

    let before = lock_text(&scratch);
    let error = Pin::new(&stable, stable.source_ref.clone())
        .expected(&pinned.pin_id)
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("approval-required:"), "{error}");
    assert_eq!(lock_text(&scratch), before, "a refused pin leaves the lock alone");
    assert_eq!(provenance_lines(&scratch).len(), 1);

    let moved = Pin::new(&stable, stable.source_ref.clone())
        .expected(&pinned.pin_id)
        .approve()
        .run(&scratch)
        .unwrap();
    assert_eq!(moved.check.kind, CheckKind::TagMoved);
    assert_eq!(moved.check.current.commit, second);
    let provenance = provenance_lines(&scratch);
    assert_eq!(provenance.len(), 2);
    assert_eq!(provenance[1]["check"], "tag-moved");
    assert_eq!(provenance[1]["resolved_commit"], second);
}

#[test]
fn a_rewritten_branch_needs_fresh_approval() {
    let scratch = Scratch::new("branch-rewrite");
    let repo = init_repo(&scratch, "tweaks");
    let root = commit_file(&repo, "manifest.json", &manifest("tweaks", "1.2.1dev"), "root");
    let pinned_commit = commit_file(&repo, "notes.md", "first\n", "first");
    let dev = entry(
        "tweaks",
        &repo,
        Channel::Dev,
        SourceRef::new(RefKind::Branch, "main"),
    );
    let pinned = Pin::new(&dev, dev.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    assert_eq!(pinned.check.current.commit, pinned_commit);

    // Rewrite the branch: the pinned commit is no longer in its history.
    git(&repo, &["reset", "--hard", &root]);
    let rewritten = commit_file(
        &repo,
        "manifest.json",
        &manifest("tweaks", "1.2.1dev").replace("\"version\"", "\"note\": \"rewritten\", \"version\""),
        "rewritten",
    );
    assert_ne!(rewritten, pinned_commit);

    let outcome = check(&scratch, &dev, false);
    assert_eq!(outcome.check.kind, CheckKind::BranchRewritten);
    assert!(outcome.check.requires_approval);
    assert!(outcome.check.summary.contains("rewritten"), "{}", outcome.check.summary);

    let before = lock_text(&scratch);
    let error = Pin::new(&dev, dev.source_ref.clone())
        .expected(&pinned.pin_id)
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("approval-required:"), "{error}");
    assert_eq!(lock_text(&scratch), before);
}

#[test]
fn a_re_uploaded_asset_is_an_update_and_a_wrong_digest_is_refused() {
    let scratch = Scratch::new("asset");
    let repo = init_repo(&scratch, "wifi");
    let commit = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "-a", "v1.2.1", "-m", "release 1.2.1"]);
    let media = scratch.path("media");
    fs::create_dir_all(&media).unwrap();
    let first_upload = b"first upload bytes";
    fs::write(media.join("wifi-1.2.1.scpkg"), first_upload).unwrap();

    let mut asset = asset_entry(
        "wifi",
        &repo,
        "v1.2.1",
        "wifi-1.2.1.scpkg",
        &sha256_bytes(first_upload),
    );
    let pinned = Pin::new(&asset, asset.source_ref.clone())
        .allow_unsigned()
        .media(&media)
        .run(&scratch)
        .unwrap();
    assert_eq!(pinned.check.current.commit, commit);
    assert_eq!(pinned.check.current.bundle_sha256, sha256_bytes(first_upload));
    assert_ne!(
        pinned.check.current.bundle_sha256,
        pinned.check.current.manifest_sha256,
        "artifact digest and manifest digest stay separate"
    );

    // Re-uploaded bytes under the same tag and commit. The index has to be
    // updated by the owner first (`source add --replace`); until then the
    // declared digest must disagree with the file — and a digest mismatch is a
    // stop, not a repair.
    fs::write(media.join("wifi-1.2.1.scpkg"), b"second upload bytes").unwrap();
    let before = lock_text(&scratch);
    let error = Pin::new(&asset, asset.source_ref.clone())
        .expected(&pinned.pin_id)
        .media(&media)
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("asset-digest:"), "{error}");
    assert_eq!(lock_text(&scratch), before, "a digest mismatch writes nothing");

    // Once the index records the new digest, the re-upload is an update.
    asset.asset = Some(ReleaseAsset {
        release: String::new(),
        id: String::new(),
        name: "wifi-1.2.1.scpkg".into(),
        sha256: sha256_bytes(b"second upload bytes"),
    });
    let outcome = check_with_media(&scratch, &asset, false, Some(&media));
    assert_eq!(outcome.check.kind, CheckKind::AssetReuploaded);
    assert!(outcome.check.kind.is_update());
    assert!(outcome.check.summary.contains("re-uploaded"), "{}", outcome.check.summary);
    let updated = Pin::new(&asset, asset.source_ref.clone())
        .expected(&pinned.pin_id)
        .media(&media)
        .run(&scratch)
        .unwrap();
    assert_eq!(updated.check.kind, CheckKind::AssetReuploaded);
    assert_eq!(
        updated.check.current.bundle_sha256,
        sha256_bytes(b"second upload bytes")
    );
}

#[test]
fn a_stale_expectation_aborts_without_writing() {
    let scratch = Scratch::new("cas");
    let repo = init_repo(&scratch, "wifi");
    commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "v1.2.1"]);
    let stable = entry(
        "wifi",
        &repo,
        Channel::Stable,
        SourceRef::new(RefKind::Tag, "v1.2.1"),
    );
    let pinned = Pin::new(&stable, stable.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    let before = lock_text(&scratch);
    let provenance_before = provenance_lines(&scratch).len();

    // A caller that saw a different pin must lose, and nothing is written.
    let error = Pin::new(&stable, stable.source_ref.clone())
        .expected(&"0".repeat(64))
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("pin-conflict:"), "{error}");
    assert!(error.contains("nothing was written"), "{error}");
    assert_eq!(lock_text(&scratch), before);

    // A caller that expects *no* pin must also lose once one exists.
    let error = Pin::new(&stable, stable.source_ref.clone())
        .run(&scratch)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("pin-conflict:"), "{error}");
    assert_eq!(lock_text(&scratch), before);

    // A caller that expects a pin that does not exist loses too.
    let fresh = Scratch::new("cas-empty");
    let error = Pin::new(&stable, stable.source_ref.clone())
        .expected(&pinned.pin_id)
        .run(&fresh)
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("pin-conflict:"), "{error}");
    assert!(!fresh.lock().exists());
    assert_eq!(provenance_lines(&scratch).len(), provenance_before);
}

#[test]
fn offline_uses_local_paths_and_the_cache_and_never_the_network() {
    let scratch = Scratch::new("offline");
    let repo = init_repo(&scratch, "wifi");
    let commit = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1dev"), "first");
    let dev = entry(
        "wifi",
        &repo,
        Channel::Dev,
        SourceRef::new(RefKind::Branch, "main"),
    );

    // A local path (a USB stick or the owner's own checkout) works offline.
    let outcome = check(&scratch, &dev, true);
    assert_eq!(outcome.mode, "local");
    assert_eq!(outcome.check.current.commit, commit);

    // A network source without a cached copy refuses, and says so before any
    // connection: the error names the source, not a network failure.
    let mut remote = dev.clone();
    remote.repo = "https://127.0.0.1:1/scourge/wifi".into();
    let error = source::check_pin(&SourceLock::default(), &remote, &options(&scratch, true))
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("offline:"), "{error}");
    assert!(error.contains("refusing to use the network"), "{error}");
    assert!(!error.contains("Connection refused"), "{error}");

    // A cached bare copy is what `--offline` is allowed to use.
    let slot = scratch.cache().join(fetch::cache_slot("wifi", Channel::Dev));
    fs::create_dir_all(slot.parent().unwrap()).unwrap();
    let clone = Command::new("git")
        .args(["clone", "-q", "--bare"])
        .arg(&repo)
        .arg(&slot)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        clone.status.success(),
        "cannot build the cache: {}",
        String::from_utf8_lossy(&clone.stderr)
    );
    assert_eq!(
        fetch::cache_slot("wifi", Channel::Dev),
        "wifi-dev".to_string()
    );
    let cached = check(&scratch, &remote, true);
    assert_eq!(cached.mode, "cache");
    assert_eq!(cached.check.current.commit, commit);

    // The cached pin records the cache as its provenance mode and never asks
    // the network, while a non-offline local pin records `local`.
    let pinned = Pin::new(&remote, remote.source_ref.clone())
        .allow_unsigned()
        .offline()
        .run(&scratch)
        .unwrap();
    assert_eq!(pinned.mode, "cache");
    let provenance = provenance_lines(&scratch);
    assert_eq!(provenance.last().unwrap()["mode"], "cache");
    assert_eq!(provenance.last().unwrap()["offline"].as_bool(), Some(true));
}

#[test]
fn staging_is_inert_and_the_commit_is_authoritative() {
    let scratch = Scratch::new("inert");
    let repo = init_repo(&scratch, "wifi");
    let commit = commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    // A repository hook that would leave a trace if anything ran it.
    let marker = scratch.path("hook-ran");
    let hook = repo.join(".git/hooks/post-checkout");
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    let mut permissions = fs::metadata(&hook).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    fs::set_permissions(&hook, permissions).unwrap();

    git(&repo, &["tag", "v1.2.1"]);

    // An uncommitted change in the working tree is not a source: the committed
    // manifest is what is read.
    fs::write(repo.join("manifest.json"), manifest("wifi", "9.9.9")).unwrap();

    let stable = entry(
        "wifi",
        &repo,
        Channel::Stable,
        SourceRef::new(RefKind::Tag, "v1.2.1"),
    );
    let outcome = check(&scratch, &stable, false);
    assert_eq!(outcome.check.current.commit, commit);
    assert_eq!(outcome.check.current.manifest_version, "1.2.1");
    Pin::new(&stable, stable.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();
    assert!(!marker.exists(), "no repository hook was executed");
    // The working tree was not touched by the read either.
    let status = git(&repo, &["status", "--porcelain"]);
    assert_eq!(status, "M manifest.json");
}

#[test]
fn no_credentials_or_trust_material_are_stored() {
    let scratch = Scratch::new("credentials");
    let repo = init_repo(&scratch, "wifi");
    commit_file(&repo, "manifest.json", &manifest("wifi", "1.2.1"), "first");
    git(&repo, &["tag", "v1.2.1"]);
    let stable = entry(
        "wifi",
        &repo,
        Channel::Stable,
        SourceRef::new(RefKind::Tag, "v1.2.1"),
    );
    Pin::new(&stable, stable.source_ref.clone())
        .allow_unsigned()
        .run(&scratch)
        .unwrap();

    let mut files = 0;
    let mut stack = vec![scratch.state()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
                continue;
            }
            files += 1;
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            for forbidden in [
                "password",
                "PRIVATE KEY",
                "Authorization",
                "ssh-rsa",
                "known_hosts",
                "StrictHostKeyChecking",
                "IdentityFile",
                "signature",
                "public_key",
                "trusted",
            ] {
                assert!(
                    !text.contains(forbidden),
                    "{forbidden} appeared in {}",
                    entry.path().display()
                );
            }
        }
    }
    assert!(files >= 3, "the lock, the guard and the provenance were written");
    // Host-key checking is never relaxed, and no identity file is supplied.
    let ssh = fetch::ssh_command();
    assert!(ssh.contains("StrictHostKeyChecking=yes"), "{ssh}");
    assert!(!ssh.contains("StrictHostKeyChecking=no"), "{ssh}");
    assert!(!ssh.contains("-i "), "{ssh}");
}
