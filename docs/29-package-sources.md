# 29 — Package sources: the index, the source client and `sources.lock`

**Status: offline-validated, not car-validated.** Everything on this page runs
on the builder/host against temporary local repositories and a real
`scourge-pkg` binary. No part of it has been exercised on the car, and no
network fetch has been validated against a real forge — see *Known gaps*.

SCOURGE keeps three things apart on purpose:

| Layer | Question | Document |
|---|---|---|
| discovery | where may this package come from? | `scourge-index@1` |
| resolution | which full commit does that name mean *now*? | a staged fetch |
| installation | what is installed on this car? | the receipt |

`sources.lock` sits between resolution and installation. It records what a
source *resolved to* the last time the owner looked; it is not installed state
and it installs nothing.

## `scourge-pkg source add|list|check|switch|reset`

```
scourge-pkg source add <index.json|entry.json|inline-json> [--replace]
scourge-pkg source list [--json]
scourge-pkg source check <id> [--channel stable|dev] [--offline] [--media DIR]
scourge-pkg source switch <id> --ref tag:N|branch:N|commit:SHA|asset:REL
        [--expected-pin PIN|none] [--approve] [--allow-unsigned] [--offline]
scourge-pkg source reset <id>
```

* `add` merges an index document (or a single entry) into
  `<state>/index.json`. Re-adding an identical entry is a no-op; a conflicting
  entry is refused unless `--replace` says otherwise — that is how a new
  release-asset digest is recorded.
* `list` shows the index next to the current pin. A pin with no index entry is
  still printed, marked *not in the index*.
* `check` fetches, resolves, reads the manifest **from the commit** and
  reports one of: `first-pin`, `no-change`, `same-version-new-commit`,
  `version-advanced`, `tag-moved`, `branch-rewritten`, `manifest-rewritten`,
  `asset-reuploaded`. It exits `10` when there is an update and `0` when there
  is nothing to do.
* `switch`/`reset` write the pin only after the fetch resolves and every
  digest verifies. `reset` pins the index default for that channel.

## What counts as an update

The resolved commit is authoritative, in this order:

1. **Commit.** A branch that advanced at the *same* manifest version is
   `same-version-new-commit` — an update. A manifest version is never used to
   decide "no update".
2. **Tag force-move / branch rewrite.** A tag that now peels to a different
   commit (`tag-moved`) or a branch whose pinned commit is no longer an
   ancestor (`branch-rewritten`) is reported on its own and needs a fresh
   `--approve`. It is never folded into a normal update.
3. **Artifact.** For a release asset, the downloaded bytes are verified
   against the index digest and then compared with the pin's digest. A
   re-upload at the same tag and commit is `asset-reuploaded`. A digest
   mismatch is `asset-digest:` and a stop; a missing digest is refused before
   anything is fetched.

Ancestry is exact for a local path. A shallow network stage cannot prove it,
and unknown ancestry is reported as `branch-rewritten` (approval needed)
rather than assumed to be a fast-forward. `--depth 0` fetches full history.

## Compare-and-swap, not last-writer-wins

Every pin write is a CAS on `pin_id` — a digest of
`(repo, commit, subdir, artifact digest, channel, manifest digest)`. It is
recorded in the lock, so a hand-edited pin is caught, and a caller can name
the exact pin it expects:

```
scourge-pkg source switch wifi --ref branch:main --expected-pin 9f3c…
```

The default expectation is the pin as it stood when the command started, and
the comparison is repeated under an advisory lock at write time. A concurrent
writer makes the command fail with `pin-conflict:` and nothing is written.
`--expected-pin none` means "there must be no pin here".

Each successful change appends one line to `audit/sources.jsonl`: what was
asked for, the resolved commit, both digests, the previous pin, the check
kind, the trust decision, the fetch mode, the tool version and the time.

## Trust: the repo-trust H1

Package signing is deferred (issue #9). A first pin from a repository the lock
has never recorded is the **`repo-trust` H1**: it names the repository, the
commit and the artifact digest (or the manifest digest for a checkout), and
`source switch` refuses without `--allow-unsigned`. That flag is the owner's
consent; it is not a signature check and needs no trust store. Classification
is `trust.starts_with("signed:")` → signed, everything else → unsigned, so a
`repo-trust` string can never suppress the H1.

`SourceTrustFact` / `warnings::repo_trust_h1` expose the same warning to the
install planner. An unsigned install from a source-managed repository carries
it too: `plan`/`apply` accept `--source <id>` (with `--channel`), the manager
reads that id's pin out of `sources.lock` (`source::provenance_for_bundle`),
refuses a pin whose manifest digest is not this bundle's, and puts the pin —
repo, ref, commit, channel, manifest and artifact digests, pin id — in the
plan, so it is part of `plan_sha256` and `consent_fp`, and in the receipt when
the install lands. The bundle format still carries no provenance of its own:
manifest parsing rejects unknown fields, so a bundle cannot name a repository
it did not come from.

## Fetching

* **Local path / USB.** Read in place, read-only. Nothing is copied, nothing is
  executed, and the *committed* manifest is read — an uncommitted edit in the
  owner's checkout is not a source.
* **Network.** `git fetch` over the owner's own `ssh` into a throwaway **bare**
  repository under the system temporary directory. There is no working tree, so
  no repository content is checked out, executed or sourced. Annotated tags are
  peeled to commits.
* **Offline.** `--offline` uses a local path or a cached copy and **never**
  falls back to the network. A network source with no cache is
  `offline: … refusing to use the network`.

Hardening, on every call: `StrictHostKeyChecking=yes`, `BatchMode=yes`,
`NumberOfPasswordPrompts=0`, no `-i`, no credential helper, no prompt
(`GIT_ASKPASS=/bin/false`), `core.hooksPath=/dev/null`, submodule recursion
off, `protocol.ext.allow=never`, and the protocol allowlist `ssh:https`. No
credential is read, written or stored; nothing sensitive is logged. A
repository URL with embedded credentials is refused at validation time.

Caps: a wall-clock timeout per `git` call (`--timeout`, default 120 s), a
download cap per asset, a manifest cap, and a cap on the cached stage.

## Known gaps

1. **No forge transport for release assets.** Assets are read from `--media`
   or the cache and verified; fetching one over HTTP is not implemented, and a
   network asset fetch fails with `asset-missing:` rather than guessing.
2. **No receipt coupling.** `switch` writes `sources.lock`; it does not yet
   commit a `SourcePin` transaction operation together with a receipt (WS4
   task 6). The CAS and the provenance line are in place; the transaction join
   is not.
3. **Provenance is opt-in per install.** Only `plan`/`apply --source <id>`
   record a pin. A plain bundle path is a local/USB install with no source,
   and the web/download planner does not pass `--source` yet.
4. **Private-network SSH is untested here.** What is tested is the hardening
   and the absence of stored credentials, not a real private repository.
5. No catalog UI, no unattended updates, no repository creation — deliberately
   out of scope for phase 1.
