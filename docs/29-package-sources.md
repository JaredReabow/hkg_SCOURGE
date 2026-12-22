# 29 — Package sources: the index, the source client and `sources.lock`

**Status: offline-validated, not car-validated.** Everything on this page is
transcribed from `scourge-pkg` on the builder/host against temporary local
repositories, local bare repositories reached through a wrapper `ssh`, and
closed loopback ports. The HTTPS release-asset *transport* (TLS, redirects,
hop accounting) was validated in an earlier lane against a local TLS server
with a throwaway certificate, never against a real forge. No part of this
page has been exercised on the car.

**Lifecycle context:** this page covers discovery and resolution only.
Installation, verification, rollback and migration are in
[`docs/38-installation-and-migration.md`](38-installation-and-migration.md).
`source add`, `list`, `check`, `switch` and `reset` never install anything;
a source pin is not a signature or trust decision, and the supported
manager-first car flow uses the signed bundle + provisioned trust key and
consent rules in `docs/33`/`docs/38`, not a source pin as a substitute.

SCOURGE keeps three things apart on purpose:

| Layer | Question | Document |
|---|---|---|
| discovery | where may this package come from? | `scourge-index@1` |
| resolution | which full commit does that name mean *now*? | a staged fetch |
| installation | what is installed on this car? | the receipt |

`sources.lock` sits between resolution and installation. It records what a
source *resolved to* the last time the owner looked; it is not installed state
and it installs nothing.

## No signatures, no trust store

Source handling involves **no signing and no trust store**, at any step:

* there is no key, no keyring, no signature field and no signature check on
  the index, on a pin or on a fetched tree;
* `sources.lock` holds digests and commits only — `pin_id` is an *integrity*
  digest, not an attestation;
* `--allow-unsigned` is the owner's consent, not a verification result. It
  never means "a signature was checked";
* no trust directory is read or required for `source add|list|check|switch|
  reset`. A missing trust directory is normal.

What the digests give you is reproducibility and change detection: the same
source name that now means different bytes is a stop, not a silent re-pin.
They do not tell you who wrote the bytes. Package signing is deferred
(issue #9); docs/25 covers the bundle side.

## Command surface

The usage block is printed by `scourge-pkg --help` (also `-h`, also no
argument). `scourge-pkg source --help` is **not** a help path: it exits 1 with
`source needs add, list, check, switch or reset`. The source section reads:

```
scourge-pkg source add <index.json|entry.json|inline-json> [--index FILE] [--replace] [--json]
scourge-pkg source list [--json]
scourge-pkg source check <id> [--channel stable|dev] [--offline] [--media DIR]
    [--json] [--depth N] [--timeout SECS]
    [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
scourge-pkg source switch <id> --ref tag:NAME|branch:NAME|commit:SHA|asset:RELEASE
    [--channel stable|dev] [--expected-pin PIN|none] [--approve] [--allow-unsigned]
    [--offline] [--media DIR] [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
scourge-pkg source reset <id> [--channel stable|dev] [--approve] [--allow-unsigned]
    [--offline] [--media DIR] [--asset-origin https://HOST[:PORT]] [--asset-redirects N]
```

* `add` reads an argument that starts with `{` as inline JSON, otherwise as a
  file. A document with a `schema` key is a whole index; anything else is one
  entry, wrapped. The entries are merged into `<root>/state/index.json` (or
  `--index FILE`). Re-adding an identical entry prints
  `no change: N entries already indexed` and writes nothing. A conflicting
  entry — same `(id, channel)`, different repository or ref — is refused, and
  `--replace` is the explicit override (that is how a new release-asset digest
  is recorded). It never fetches.
* `list` prints the index next to the current pin (`<commit7> <pin12>` or
  `unpinned`). A pin the index no longer advertises is still printed, marked
  `(not in the index)`. It never fetches.
* `check` fetches, resolves, reads the manifest **from the resolved commit**
  and classifies. It writes nothing — no lock, no audit line.
* `switch` requires `--ref`; `reset` refuses `--ref` and re-pins the index
  default. Both write the pin only after the fetch resolves and every digest
  verifies, and only if the lock still matches `--expected-pin`.
* Flags accepted by the parser but not printed in the usage block:
  `--index FILE` on `list`/`check`/`switch`/`reset`, `--cache DIR` and
  `--depth N`/`--timeout SECS` on `check`/`switch`/`reset`. Flag values are
  `--name VALUE` or `--name=VALUE`; a value that starts with `-` is not
  consumed as the flag's value.

`--channel` defaults to `stable`. Both channels are separate keys: `source
check wifi --channel dev` never falls back to the stable entry. Unknown id:

```
ERROR: index: `nosuch` is not indexed; add its index entry first (`source list` shows what is indexed)
```

Wrong channel:

```
ERROR: index: `tweaks-core` has no stable source (indexed channels: dev)
```

Unknown channel value (`--channel beta`):

```
ERROR: channel: unknown channel `beta` (want stable or dev)
```

## The index document: `scourge-index@1`

```json
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "wifi",
      "repo": "https://forge.example/scourge/wifi.git",
      "path": ".",
      "manifest": "manifest.json",
      "channel": "stable",
      "ref": {"kind": "tag", "name": "v1.2.1"}
    }
  ]
}
```

| Field | Required | Rule |
|---|---|---|
| `schema` | yes | exactly `scourge-index@1`; anything else is `index-schema:` |
| `packages` | yes | array of entries; `(id, channel)` is the key |
| `id` | yes | the manifest's package id (`valid_id`); invalid is `id:` |
| `repo` | yes | a git URL or a local path (below) |
| `path` | no | repository subdirectory, default `.`; `subdir` is an accepted alias and serialises back as `path` |
| `manifest` | no | manifest file name inside `path`, default `manifest.json`, must end in `.json` |
| `channel` | yes | `stable` or `dev` |
| `ref` | yes | `{"kind": K, "name": N}`, `K` ∈ `tag`, `commit`, `branch`, `asset` |
| `asset` | exactly when `K` is `asset` | `{"release"?, "id"?, "name", "sha256"}` |

Unknown fields are refused: `index-field: unknown field `trusted`, expected one
of `id`, `repo`, `path`, `subdir`, `manifest`, `channel`, `ref`, `asset` …`.
Two entries with one `(id, channel)` are `index-duplicate: <id> appears twice
in channel <channel>`; one id may carry both a stable and a dev entry.

`repo` is either a path the owner controls (`/srv/git/wifi`, `./wifi`,
`wifi`) or a URL (`https://…`, `ssh://…`, `git@host:path`). It is refused when
it is empty, longer than 512 bytes, contains whitespace or control
characters, has a `..` component, starts with `-`, or embeds a password
(`user:password@`) — `repo: repository URL embeds credentials (user:password@);
strip them and use an SSH agent or a credential helper`. That refusal is
checked before any other, so the credential is never echoed into an error,
the lock or the audit trail.

`path` is `.` or a relative path with no empty, `.` or `..` component, no
leading `/`, no backslash, no whitespace, no trailing `/`:

```
ERROR: path: repository subdirectory `../outside` traverses with `..`
```

`manifest` is a relative `.json` name, never absolute, never `..`. A manifest
declared by the index but absent from the resolved commit is a stop, not an
empty package:

```
manifest: <id> declares `packages/foo/manifest.json`, which is not in commit <sha>
```

### `kind:name` refs

`tag` and `asset` resolve `refs/tags/<name>^{commit}` (annotated tags are
peeled to their commit). `branch` resolves `refs/heads/<name>^{commit}`, then
`refs/remotes/origin/<name>^{commit}` for a checkout holding only the fetched
remote branch. `commit` is the object itself.

* `commit` names are 7–40 **lowercase** hex characters: `abcdef0` is a valid
  abbreviated commit id and `source add` accepts it; `ABCDEF0` (uppercase) and
  anything shorter than 7 or longer than 40 is refused.
* tag/branch names are ≤255 bytes, do not start with `-`, `.` or `/`, do not
  end with `/`, `.` or `.lock`, and contain no `..`, `//`, `@{`, whitespace,
  control character or any of `~^:?*[\`.
* a name that resolves to nothing is `ref-missing: <kind>:<name> does not
  resolve in <repo>`; there is no kind fallback anywhere.

`--ref` without a kind prefix:

```
ERROR: ref: `main` is missing the `kind:` prefix
```

Unknown kind:

```
ERROR: ref: unsupported ref kind `sha` (want tag, commit, branch or asset)
```

`--ref` cannot turn an asset source into a checkout or the reverse:

```
ERROR: ref: `wifi` is not a release-asset source; --ref may change the release name, not whether the source is an asset
```

### The `asset` block

| Field | Rule |
|---|---|
| `release` | release identity; empty means "the entry's tag". When set it must equal that tag |
| `id` | forge asset id; the identity when present, otherwise the name is |
| `name` | plain file name: no `/`, no `\`, not starting with `.`, no whitespace, ≤255 bytes |
| `sha256` | the **artifact** digest, 64 lowercase hex characters |

The asset's identity is `(release, asset)`; its digest is separate from the
manifest digest the lock records as `manifest_sha256`. An asset entry without
a block, or a non-asset entry carrying one, is refused (`asset:`). A digest
that is not 64 lowercase hex characters is `sha256:`; a declaration that
disagrees with the entry's tag is `asset: … declares release … but the entry
refs tag …`.

The commit and the manifest of an asset entry still come from the repository
(the asset is packed from it); only the artifact bytes come from the asset.

## Version display

Every reported version is built from the manifest **at the resolved commit**:

```
display version = <manifest version with any +build metadata removed> + "+" + <first 7 hex of the commit>
```

`1.2.1dev` → `1.2.1dev+9e608de`, `1.2.1` → `1.2.1+9e608de`,
`1.2.1-rc1` → `1.2.1-rc1+9e608de`, and `1.2.1+1111111` → `1.2.1+9e608de`
(existing build metadata is replaced, never doubled).

This applies to **every** ref kind, tag included: a tag does not display as
its tag name. The tag appears only as `tag:v1.2.1` in `ref`/`requested_ref`
and in the moved-tag summary. Both the manifest version and the result must
parse as a package version: exactly `x.y.z`, an optional `dev` or `rcN`
suffix, an optional `+<7-40 lowercase hex>` build suffix.

The display string is for humans. Identity and every update decision use the
commit and the digests; `1.2.1dev+abc1234` is never compared. In `--json`
output the raw manifest version is `manifest_version` and the derived string
is `display_version`.

## `sources.lock`: candidate pins

```json
{
  "schema": 1,
  "sources": [
    {
      "id": "wifi",
      "repo": "ssh://git@forge.example/scourge/wifi.git",
      "subdir": ".",
      "requested_ref": "asset:v1.2.1",
      "resolved_commit": "7a9161445d0e4f260f1220661ed90da35e27ef4d",
      "channel": "stable",
      "manifest_sha256": "4593598fb1522d75599a7d6b47586af17fe084f640d826535456d8e95662983f",
      "bundle_sha256": "fee19ee9931cf7f5f2b8321a7cfd6195ef12910d804847cc1c689ce3831922ef",
      "asset": "4242",
      "pin_id": "fa5eb0ca47f8957ddc31045610355c5165aaa9815d3b0f9e4cd38fb1188c7698",
      "fetched_at": 1796831424
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `schema` | `1`; anything else is `lock-schema:` |
| `id`, `channel` | the key; a duplicate is `lock-duplicate:` |
| `repo`, `subdir` | discovery origin, re-validated on load |
| `requested_ref` | the ref as asked for, as `kind:name`, so a later `check` can tell a moved tag from a rewritten branch |
| `resolved_commit` | full 40-hex commit; a short one is a refusal |
| `manifest_sha256` | digest of the manifest **document** |
| `bundle_sha256` | digest of the **artifact** bytes; required for an asset pin, absent for a checkout (whose artifact is its manifest) |
| `asset` | asset id (or name) for an asset pin; present only for one |
| `pin_id` | digest naming this exact pin; recomputed on load, a hand-edited pin is `pin-id:` |
| `fetched_at` | Unix seconds |

Unknown fields are `lock-field:`. A missing file is an empty lock, not an
error.

`pin_id = sha256("scourge-pin@1|<repo>|<commit>|<subdir>|<artifact>|<channel>|
<manifest>")`, where `<artifact>` is `bundle_sha256` when set and
`manifest_sha256` otherwise. Both digests are in the preimage, so a same-commit
rewrite cannot pass a compare-and-swap check.

### Compare-and-swap, not last-writer-wins

```
scourge-pkg source switch wifi --ref branch:main --expected-pin 08708352e2e6…
```

* the default expectation is the pin as it stood when the command started;
* `--expected-pin none` means "there must be no pin here";
* a stale or missing expectation fails before the fetch and again under the
  advisory lock (`state/sources.lock.flock`) at write time;
* nothing is written on a conflict, and the message names the pin that is
  actually there:

```
ERROR: pin-conflict: `wifi` is already pinned as 08708352…4260c in channel stable; pass --expected-pin 08708352…4260c (nothing was written)
```

Each successful change appends exactly one line to `audit/sources.jsonl`
(bounded append, 4 MiB): schema, id, channel, repo, subdir, requested ref,
resolved commit, both digests, pin id, previous pin id, expected pin id, check
kind, trust decision, `allow_unsigned`, `offline`, fetch mode (`local`,
`network`, `cache`), tool, tool version, time. Digests and commits only — no
credential, no URL userinfo.

## Exit codes

| Command | 0 | non-zero |
|---|---|---|
| `source add`, `source list` | success (a no-op add included) | 1 (any refusal) |
| `source check` | `no-change` | **10** for an available update (`first-pin`, `same-version-new-commit`, `version-advanced`, `tag-moved`, `branch-rewritten`, `manifest-rewritten`, `asset-reuploaded`); **1** for a hard failure |
| `source switch`, `source reset` | pin written | 1 (any refusal) |

`10` is a report, not an error: it says "there is something new to pin" and
nothing was written. `1` says the command could not answer. A script must
treat them differently — conflating them hides a broken source as "update
available".

Check kinds, exactly as printed and as emitted in `--json`:

| Kind | Meaning | `--approve` needed |
|---|---|---|
| `first-pin` | no pin for this `(id, channel)` yet | no (`--allow-unsigned` is) |
| `no-change` | same commit, same digests, same manifest | no |
| `same-version-new-commit` | commit moved, manifest version did not | no |
| `version-advanced` | commit moved and the manifest version moved | no |
| `asset-reuploaded` | same commit, new artifact digest | no |
| `tag-moved` | the same tag now peels to a different commit | **yes** |
| `branch-rewritten` | the pinned commit is not a proven ancestor | **yes** |
| `manifest-rewritten` | same commit, different manifest bytes or subdir | **yes** |

## Failure codes

Every refusal is written to stderr prefixed `ERROR: ` and starts with a stable
code, so a script can branch on it; the tail may then carry the tool's own
multi-line message (git and ssh stderr). The codes this page can produce:

| Code | When | Example text |
|---|---|---|
| `index-schema:` | wrong index schema | `unsupported index schema `scourge-index@2` (want scourge-index@1)` |
| `index-field:` | unknown/malformed field | `unknown field `trusted`, expected one of …` |
| `index-duplicate:` | same `(id, channel)` twice | `dup appears twice in channel stable` |
| `index-conflict:` | `add` would shadow an existing entry | `wifi in channel stable is already indexed from `/srv/git/wifi` with ref tag:v1.2.1; remove the index file to replace it` |
| `id:` | invalid package id | `invalid package id `…``  |
| `repo:` | unusable repository value, or not a git repository | `repository `/tmp/x` is not a directory` |
| `path:` | bad subdirectory | `repository subdirectory `../outside` traverses with `..`` |
| `manifest:` | bad manifest name, or absent from the commit | `wifi declares `manifest.json`, which is not in commit <sha>` |
| `ref:` | bad ref spelling/kind | `` `main` is missing the `kind:` prefix `` |
| `ref-missing:` | the ref does not resolve | `tag:v9 does not resolve in /srv/git/wifi` |
| `commit:` | not a full/short-hex commit | `git resolved `…` to `…`, which is not a full commit` |
| `sha256:` | not 64 lowercase hex | `… is not 64 lowercase hex characters` |
| `asset:` | bad asset block / kind mismatch | `entry `wifi` uses ref kind asset without an asset name and sha256` |
| `asset-digest:` | artifact bytes disagree with the pin, or an asset install carries no artifact digest | `wifi-1.2.1.scpkg has sha256 <actual>, index pins <expected>` |
| `asset-scheme:` | non-`https` release origin | `repository `ssh://forge.example/scourge/wifi.git` for asset-ssh uses `ssh`; only https:// release assets are fetched, and no asset origin is allowlisted` |
| `asset-origin:` | origin not allowlisted, ambiguous, or not an origin | `` `https://mirror.example/path` must be an origin (https://host[:port]), not a path `` |
| `asset-url:` | URL that cannot carry an asset | `… carries a fragment; refusing it` |
| `asset-credentials:` | userinfo in a release URL | `refusing a URL with embedded credentials (https://forge.example/x)` |
| `asset-redirect:` | redirect refused or over budget | `… redirects to https://evil.example/x; 0 redirect hop(s) are allowed for this source (default 0)` |
| `asset-http:` | non-2xx answer | `… answered HTTP 404; nothing was staged` |
| `asset-size:` / `asset-timeout:` | caps | `… is larger than the 67108864-byte cap; nothing was staged` |
| `asset-fetch:` / `asset-transport:` | curl failed / absent | `curl is not on PATH; refusing to fetch `wifi.scpkg` …` |
| `asset-missing:` | local repository, no medium | `no local copy of `wifi.scpkg` …; pass --media DIR with the release assets on it` |
| `offline:` | `--offline` cannot be served locally | `no cached copy of <repo> for <id>/<channel> in <slot>; refusing to use the network` |
| `fetch:` | the git fetch failed | `ssh://… for wifi/stable: fatal: Could not read from remote repository.` |
| `size-cap:` | manifest or cached stage over its cap | `` `manifest.json` at <sha> is 2097152 bytes, over the 1048576-byte cap `` |
| `git-timeout:` | one `git` call over `--timeout` | `git did not finish within 120s and was killed` |
| `ancestry:` | `merge-base` could not answer | `cannot compare <a> with <b>: …` |
| `pin-conflict:` | the lock moved under the caller | see above; nothing was written |
| `pin-id:` | a hand-edited lock pin | `lock entry `wifi` records pin … but its content hashes to …` |
| `pin-missing:` | `plan`/`apply --source` with no pin | `` `wifi` has no stable pin in …; run `source switch wifi` … `` |
| `pin-mismatch:` | the bundle's manifest is not the pinned one, or an asset bundle's artifact is not the pinned artifact | `the stable pin for `wifi` records manifest … at commit …, but this bundle's manifest is …` |
| `provenance:` | a receipt/pin record that does not hash to itself | `pin id `…` does not name these fields` |
| `approval-required:` | `tag-moved`, `branch-rewritten`, `manifest-rewritten` without `--approve` | `wifi stable: tag v1.2.1 force-moved 81ec0b3 -> b8abf36; requires fresh approval (--approve); nothing was pinned` |
| `repo-trust (H1 warn-…):` (a family, not a `code:` prefix) | first pin from a repository the lock never recorded, without `--allow-unsigned` | `… Nothing was pinned; pass --allow-unsigned to accept this repository and commit.` |

## Fetching

Three modes, and no fallback between them.

* **Local path / USB.** The path is canonicalised, checked to be a git
  repository, and used **in place, read-only**. Nothing is copied and no
  network is touched. The manifest is read from the resolved commit's blob, so
  an uncommitted edit in the owner's checkout is not a source.
* **Network.** `git fetch` over the owner's own `ssh` (or `https`) into a
  throwaway **bare** repository under the system temporary directory, removed
  when the stage is dropped. There is no working tree, so nothing in the
  fetched tree is checked out, executed or sourced.
* **Offline.** `--offline` serves a local path in place, or a cached copy of a
  network source, and **never** reaches the network. A network source with no
  cache is a refusal, not a retry.

Command shape (fixed, from the implementation):

```
git -c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.symlinks=false \
    -c submodule.recurse=false -c fetch.recurseSubmodules=false \
    -c protocol.ext.allow=never -c gc.auto=0 -c advice.detachedHead=false \
    -c init.defaultBranch=scourge-stage fetch --quiet --no-tags \
    --no-recurse-submodules --no-write-fetch-head <repo> <refspec>
```

Environment for every `git` call:

```
GIT_TERMINAL_PROMPT=0
GIT_ASKPASS=/bin/false
GIT_SSH_COMMAND=ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0
GIT_ALLOW_PROTOCOL=ssh:https
GIT_PROTOCOL_FROM_USER=0
```

`GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE` are removed from the inherited
environment. `GIT_ALLOW_PROTOCOL` is the git-level transport allowlist, so
`git://`, `ftp://`, `file://` and `ext::` are refused by git itself before a
connection — for a source URL:

```
ERROR: fetch: git://127.0.0.1:1/scourge/wifi for proto/stable: fatal: transport 'git' not allowed
```

`GIT_SSH_COMMAND` is **set by the manager**, not inherited: a value in the
environment (including an owner's own wrapper) is replaced for source
fetches, so host-key policy cannot be relaxed from the environment. `ssh` is
whatever the manager's `PATH` resolves, and inside it:

* `BatchMode=yes` and `NumberOfPasswordPrompts=0` — never prompts;
* `StrictHostKeyChecking=yes` — an unknown host key is
  `Host key verification failed`. It is never `no` or `accept-new`, and
  `UserKnownHostsFile` is never redirected;
* no `-i`, no `-F`, no `ProxyCommand`, no password: authentication is
  whatever the owner's `ssh` configuration and agent already offer. Nothing
  is read, written or stored, and no credential appears in any command line,
  error or audit line;
* git may append `-o SendEnv=GIT_PROTOCOL` after these options.

`--depth` defaults to 1. `--depth 0` is accepted and means **full history**
(no `--depth` argument is passed to git), and only a depth above 0 makes the
stage shallow. A `branch` stage whose depth is exactly 1 — the default, or an
explicit `--depth 1` — also fetches full history, because ancestry is what
separates "advanced" from "rewritten". Any other positive depth makes ancestry
across the boundary unprovable, and unprovable ancestry is reported as
`branch-rewritten`, which needs `--approve`.

Cache: a successful network stage is retained (best effort) at
`<root>/state/sources/cache/<id>-<channel>`, capped at 512 MiB
(`size-cap: staged source exceeds …; not cached`). A failure to retain is a
`note:` warning, not an error.

### Release assets

An asset pin needs the repository (commit + manifest) **and** the artifact
bytes. The bytes come from, in this order:

1. `--media DIR`: `DIR/<asset name>` or `DIR/<id>/<asset name>` (a USB stick
   or a release directory);
2. the cache (`DIR/<asset name>`);
3. for a network entry that is not `--offline`: the forge's own release URL
   over HTTPS.

The URL is
`<origin><repo path with .git removed>/releases/download/<release>/<asset>`.
The origin is the repository's own when it is `https://`; otherwise exactly
one `--asset-origin https://HOST[:PORT]` must be named, so an `ssh://`
repository can still publish assets on an HTTPS mirror. Zero or two candidate
origins for a non-https repository is a refusal, not a guess.

Every download is verified against the index `sha256` before it is staged;
the bytes are capped at 64 MiB (enforced by `--max-filesize` and again on the
received bytes), the transfer at `--timeout` seconds (default 120), and the
partial file is removed on every failure. A digest mismatch is a stop and is
never retried, never replaced from the cache, never re-pinned.

`curl` is invoked with a fixed argument vector: `-q` (no config file),
`--proto =https`, `--tlsv1.2`, `--max-filesize`, `--max-time`,
`--connect-timeout`, `--globoff`, `--max-redirs <N>` (default 0), no
`--location`, no `--insecure`, no `--user`, no `--netrc`, no proxy option; and
with `CURL_HOME`, `CURL_CA_BUNDLE`, `CURL_SSL_BACKEND`, `SSL_CERT_FILE`,
`SSL_CERT_DIR` and every `*_proxy` variable removed from the environment.
Redirects are followed by hand: each hop's origin is checked against the same
allowlist before its body is read. Only `https://` is fetched — `http`,
`ftp`, `file` and an opaque scheme are refused with the scheme named before
any connection. A missing `curl` is a refusal (`asset-transport:`); there is
no fallback transport and no bundled TLS stack.

## Worked examples

The transcripts below are real output with paths shortened. The pin ids and
commits differ per repository, so treat them as shapes, not constants.

### 1. Single-package repository, pinned by tag

`entry.json` (a single entry; a whole `{"schema", "packages"}` document works
too):

```json
{
  "id": "wifi",
  "repo": "https://forge.example/scourge/wifi.git",
  "channel": "stable",
  "ref": {"kind": "tag", "name": "v1.2.1"}
}
```

`path` and `manifest` are omitted, so they default to `.` and
`manifest.json`.

```
$ scourge-pkg source add entry.json
added wifi                 stable tag:v1.2.1       https://forge.example/scourge/wifi.git

$ scourge-pkg source list
wifi                 stable tag:v1.2.1       unpinned             https://forge.example/scourge/wifi.git

$ scourge-pkg source check wifi
wifi stable: first pin from https://forge.example/scourge/wifi.git at 9e608de (1.2.1dev+9e608de)
  repo-trust H1: first install from https://forge.example/scourge/wifi.git; the pin needs --allow-unsigned
$ echo $?
10

$ scourge-pkg source switch wifi --ref tag:v1.2.1
ERROR: repo-trust (H1 warn-477e447e3e1ef4a5): This is the first install from `https://forge.example/scourge/wifi.git` at commit 9e608de392bf43e45a2715866767508919776928 (sha256 0eeb76f9…14bc). Package signing is deferred (issue #9), so nothing authenticates these bytes: the only reason to trust them is that you recognise this repository and this commit. Check the commit and digest before continuing. Nothing was pinned; pass --allow-unsigned to accept this repository and commit.
$ echo $?
1

$ scourge-pkg source switch wifi --ref tag:v1.2.1 --allow-unsigned
wifi stable: first pin from https://forge.example/scourge/wifi.git at 9e608de (1.2.1dev+9e608de)
  pinned wifi stable at 9e608de (pin 08708352e2e6)
  switch version, source 1.2.1dev+9e608de
  trust: unsigned:repo-trust
  H1 warn-477e447e3e1ef4a5 First install from a new repository
  This is the first install from `https://forge.example/scourge/wifi.git` at commit 9e608de3… (sha256 0eeb76f9…). Package signing is deferred (issue #9), so nothing authenticates these bytes: …

$ scourge-pkg source check wifi
wifi stable: no change at 9e608de (1.2.1dev+9e608de)
$ echo $?
0

$ scourge-pkg source list
wifi                 stable tag:v1.2.1       9e608de 08708352e2e6 https://forge.example/scourge/wifi.git
```

The `version` line is `<manifest version>+<short commit>`, not the tag. The
lock records `requested_ref: "tag:v1.2.1"`, the full commit and the manifest
digest.

### 2. Monorepo subdirectory by branch, `version+commit`

One repository, one package in `packages/tweaks-core`, tracked on `main`:

```json
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "tweaks-core",
      "repo": "https://forge.example/scourge/tweaks.git",
      "path": "packages/tweaks-core",
      "channel": "dev",
      "ref": {"kind": "branch", "name": "main"}
    }
  ]
}
```

```
$ scourge-pkg source add monorepo.json
added tweaks-core          dev branch:main      https://forge.example/scourge/tweaks.git

$ scourge-pkg source switch tweaks-core --channel dev --ref branch:main --allow-unsigned
tweaks-core dev: first pin from https://forge.example/scourge/tweaks.git at 81ec0b3 (0.3.0dev+81ec0b3)
  pinned tweaks-core dev at 81ec0b3 (pin 5ad301579e63)
  switch version, source 0.3.0dev+81ec0b3
  trust: unsigned:repo-trust
  …
```

The manifest read is `packages/tweaks-core/manifest.json` **at that commit**.
Now a commit lands that does not touch the version:

```
$ scourge-pkg source check tweaks-core --channel dev
tweaks-core dev: same version 0.3.0dev, new commit 81ec0b3 -> b8abf36; update available
$ echo $?
10
```

The commit moved under an unchanged version, so it is an update — the version
is never used to decide "no update". `source reset tweaks-core --channel dev`
re-pins the index default (`branch:main`) and prints the same summary plus
`pinned … at b8abf36 (pin …)` and `reset version, source 0.3.0dev+b8abf36`.

### 3. Release asset with `--asset-origin`

The repository is private over SSH; the release asset is published on an
HTTPS mirror, so the entry names the asset and one allowed origin is supplied
per command:

```json
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "wifi",
      "repo": "ssh://git@forge.example/scourge/wifi.git",
      "channel": "stable",
      "ref": {"kind": "asset", "name": "v1.2.1"},
      "asset": {
        "id": "4242",
        "name": "wifi-1.2.1.scpkg",
        "sha256": "4593598fb1522d75599a7d6b47586af17fe084f640d826535456d8e95662983f"
      }
    }
  ]
}
```

```
$ scourge-pkg source check wifi
ERROR: asset-scheme: repository `ssh://forge.example/scourge/wifi.git` for wifi uses `ssh`; only https:// release assets are fetched, and no asset origin is allowlisted

$ scourge-pkg source check wifi --asset-origin https://mirror.example --timeout 5
ERROR: asset-fetch: https://mirror.example/scourge/wifi/releases/download/v1.2.1/wifi-1.2.1.scpkg failed (curl exit 7): …
```

The second command shows the URL that is built, and shows the refusal shape
when the mirror is not there. On a reachable mirror the same command
downloads, verifies the `sha256` and only then stages; a mismatch is
`asset-digest:` and nothing is pinned. Two origins for a non-https repository
is a refusal, as is an origin with a path:

```
ERROR: asset-origin: repository `ssh://forge.example/scourge/wifi.git` for wifi uses `ssh` and 2 asset origins are allowlisted; name exactly one
ERROR: asset-origin: `https://mirror.example/path` must be an origin (https://host[:port]), not a path
```

With no network the bytes can come from a medium instead —
`--media /media/usb/scourge/releases`, file at `DIR/wifi-1.2.1.scpkg` or
`DIR/wifi/wifi-1.2.1.scpkg` — and the digest is still verified before the
pin. The repository side does not disappear, though: the commit and the
manifest still come from a git source, so offline that means a local path
(a clone on the stick) or a cache filled by an earlier fetch. A re-upload
under the same tag and commit reports `asset-reuploaded`; the artifact digest,
not the manifest version, decides.

### 4. Private SSH repository

```json
{
  "id": "wifi",
  "repo": "ssh://git@forge.example/scourge/wifi.git",
  "channel": "stable",
  "ref": {"kind": "tag", "name": "v1.2.1"}
}
```

```
$ scourge-pkg source check wifi
wifi stable: first pin from ssh://git@forge.example/scourge/wifi.git at a08119c (1.2.1+a08119c)
  repo-trust H1: first install from ssh://git@forge.example/scourge/wifi.git; the pin needs --allow-unsigned
$ echo $?
10

$ scourge-pkg source switch wifi --ref tag:v1.2.1 --allow-unsigned
wifi stable: first pin from ssh://git@forge.example/scourge/wifi.git at a08119c (1.2.1+a08119c)
  pinned wifi stable at a08119c (pin 90ba36a0a16b)
  switch version, source 1.2.1+a08119c
  trust: unsigned:repo-trust
  …
```

What git actually ran — recorded by a wrapper `ssh` placed earlier on `PATH`,
which is how the test asserts this without a live server:

```
argv: -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0 -o SendEnv=GIT_PROTOCOL git@forge.example git-upload-pack '/srv/git/scourge/wifi.git'
env GIT_ALLOW_PROTOCOL=ssh:https
env GIT_TERMINAL_PROMPT=0
env GIT_ASKPASS=/bin/false
```

No `-i`, no identity file, no `StrictHostKeyChecking=no`, no password, and a
`GIT_SSH_COMMAND` exported by the caller (including one that asks for
`StrictHostKeyChecking=no`) is replaced by the manager's value, so it never
reaches `ssh`. Authentication is the owner's agent/`~/.ssh` configuration;
host keys must already be in `known_hosts`.

An unreachable endpoint is a hard failure, never a fallback to HTTPS:

```
$ scourge-pkg source check wifi
ERROR: fetch: ssh://git@forge.example/scourge/wifi.git for wifi/stable: ssh: Could not resolve hostname forge.example: Name or service not known
fatal: Could not read from remote repository.
…
$ echo $?
1
```

### 5. Offline from a USB stick

A complete source on removable media: the repository (a clone or a bare
repository) and, for an asset entry, the release file next to it.

```
$ ls /media/usb/scourge
releases/  wifi.git/

$ scourge-pkg source add usb-entry.json     # repo: /media/usb/scourge/wifi.git
$ scourge-pkg source check wifi --offline
wifi stable: first pin from /media/usb/scourge/wifi.git at 9e608de (1.2.1dev+9e608de)
  repo-trust H1: first install from /media/usb/scourge/wifi.git; the pin needs --allow-unsigned
$ echo $?
10

$ scourge-pkg source switch wifi --ref tag:v1.2.1 --allow-unsigned --offline
  pinned wifi stable at 9e608de (pin 08708352e2e6)
  switch version, source 1.2.1dev+9e608de
  trust: unsigned:repo-trust
```

`--offline` with a *network* source is refused rather than attempted, and the
refusal names the cache slot it wanted:

```
ERROR: offline: no cached copy of ssh://git@forge.example/scourge/wifi.git for wifi/stable in /rw_data/scourge/state/sources/cache/wifi-stable; refusing to use the network: repo: … is not a directory
```

The same holds for an asset: `--offline` with no copy on `--media` or in the
cache is `offline: no local copy of `wifi-1.2.1.scpkg` for wifi/stable;
--offline never uses the network`, with no download attempt. A cache filled by
an earlier online fetch is used in place (`mode: "cache"` in `--json`).

## Coupling to installs

`source` never installs. The join is described in full by the manager-first
lifecycle in [`docs/38`](38-installation-and-migration.md): install a signed
bundle with `plan`/`apply`, verify the receipt with `status`/`verify`, and
use `remove` (or the migrated-receipt inverse) for rollback. The optional
source binding is `plan`/`apply --source ID [--channel stable|dev]`: the
manager reads that id's pin out of `sources.lock`, refuses a missing pin
(`pin-missing:`), refuses a **checkout** pin whose manifest digest is not this
bundle's (`pin-mismatch:`), and puts repo, ref, kind, commit, channel,
manifest and artifact digests and pin id into the plan — so they are part of
`plan_sha256` and `consent_fp` — and into the receipt when the install lands.
`--allow-unsigned` is the local/devloop owner-consent gate described below,
not a car instruction: a verified signature (`signed:<key-id>`) removes the
unsigned warning, and a car release needs the signed set (`docs/33`).

An **asset** pin is exempt from that manifest-digest comparison: an asset is
packed from the repository, so its manifest is not the commit's manifest blob.
It is not exempt from binding. For an asset pin the binding fact is the
artifact digest, and it is checked at install: the manager computes the digest
of the bundle it is installing (the manifest bytes, the signature envelope
when present, and every declared payload digest after the payload was
verified), requires it, and compares it with the pin's `bundle_sha256`. A
missing digest is `asset-digest:`; different installed bytes are
`pin-mismatch:`. `bundle_sha256` is the digest of the release archive, while
`plan`/`apply` take an unpacked bundle directory, so an extracted archive does
not hash to it and is refused until the manager can consume the archive
itself (see Known gaps). A pin without `bundle_sha256` is refused.

The bundle still carries no provenance of its own (manifest parsing rejects
unknown fields), so a bundle cannot name a repository it did not come from.

## What is validated where

* **Offline-validated:** every command, flag, exit code and message on this
  page, against local repositories, a local bare repository served through a
  wrapper `ssh`, `--media` assets and closed loopback ports.
* **Offline-validated, earlier lane:** the HTTPS asset transport against a
  local TLS server with a throwaway certificate — scheme pinning, origin
  checks, hand-rolled redirects, caps and the fixed `curl` argv.
* **Not validated:** a real forge, a real private SSH server, a real mirror,
  a real USB stick on the unit, and anything on the car.

## Known gaps

1. **Transport limits.** No proxy support, no retries or resumable
   downloads, no mirror discovery, no per-entry redirect budget (the count is
   a `check`/`switch`/`reset` flag), and the TLS store is the system one — an
   extra PEM bundle exists only through the library `FetchOptions.ca_bundle`,
   the CLI has no flag for it.
2. **No receipt coupling on `switch`.** `switch` writes `sources.lock` and one
   audit line; it does not join a `SourcePin` transaction operation with a
   receipt (WS4 task 6). The CAS and the provenance line are in place, the
   transaction join is not.
3. **Provenance is opt-in per install.** Only `plan`/`apply --source <id>`
   record a pin; a plain bundle path is a local/USB install with no source,
   and the web/download planner does not pass `--source` yet.
4. **Asset installs from an archive are refused.** The manager installs an
   unpacked bundle directory and computes its artifact digest from those
   bytes; it cannot hash a `.scpkg` archive or prove that an extracted tree is
   that archive, so an asset pin (whose `bundle_sha256` is the archive digest)
   does not match and the install stops as `pin-mismatch:`. This is the safe
   direction; archive intake is not implemented.
5. **A private SSH repository is proven by invocation, not by a server.** The
   test records the exact `ssh` argv and environment git is given, and proves
   an unreachable endpoint fails instead of falling back; it does not
   authenticate to a real host.
6. No catalog UI, no unattended updates, no repository creation — out of
   scope for phase 1.
