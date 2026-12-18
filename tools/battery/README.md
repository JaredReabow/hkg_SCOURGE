# `tools/battery/` — unsigned release/transport lane

Build, pack, verify and publish-gate the **unsigned** Battery package release.
This lane is repo-trust plus hash pinning, not signing (docs/25 §2): the bundle
is built from the owner's own checkout, the manager accepts it with
`--allow-unsigned`, and every byte is re-hashable from the manifest.

**Status: offline-only.** Nothing here is VM- or car-validated, and no
package-manager path is car-validated (docs/25, AGENTS rule 7). A signed bundle
remains an optional, separate compatibility path; this lane never needs a key,
a keyring or a trust store.

## Tools

| File | Role |
|---|---|
| `pack_bundle.py` | Pack a bundle directory into a deterministic `battery-<version>.scpkg` (tar.zst) plus a `<archive>.sha256` sidecar. |
| `verify_release.py` | Verify one release: sidecar, safe extraction, manager `plan` trust decision, manifest/payload re-hash, `release.json` cross-check. |
| `build_release.py` | Build the bundle, copy the schema-2 catalog, pack, write `release.json`, then run the verifier. |
| `publish_check.py` + `CARRY_MANIFEST.json` | The reviewed carry set: exactly the first-party files, never OEM, never personal. |
| `tests/test_release.py` | Two-build identity and extractor-refusal tests. |

## Commands

```sh
# 1. one unsigned release directory
python3 tools/battery/build_release.py --source packages/battery \
    --out /tmp/opencode/release-a --version 1.0.1

# 2. verify a release that already exists
python3 tools/battery/verify_release.py /tmp/opencode/release-a/battery-1.0.1.scpkg \
    --sha256-file /tmp/opencode/release-a/battery-1.0.1.scpkg.sha256 \
    --manager packages/manager/out/bin/scourge-pkg --json

# 3. the carry gate
python3 tools/battery/publish_check.py --manifest tools/battery/CARRY_MANIFEST.json

# 4. the release tests (needs scourge-pkg for the plan assertions)
python3 tools/battery/tests/test_release.py -v
```

`build_release.py` needs a built `scourge-pkg`; build it once with
`sh packages/manager/scripts/build.sh`. The release tests skip their
manager-dependent cases when the binary is absent, and
`packages/battery/package/tests/run_all.sh` runs them only when it is present.

## What one build produces

```text
battery-<version>.scpkg          deterministic tar.zst of the bundle
battery-<version>.scpkg.sha256   `sha256  <name>` sidecar (sha256sum -c)
legacy_catalog.json              the tracked schema-2 catalog, byte-identical
legacy_catalog.json.sha256       its sidecar
release.json                     trust, manifest, archive, catalog, payload digests
bundle/                          the directory bundle the archive wraps
```

`release.json` is written before verification and rewritten with the verified
result, so it never claims more than the run proved. Two builds of the same
input into different `--out` directories are byte-identical: manifest, payload
digest list, catalog, archive and `release.json`.

## Determinism

`pack_bundle.py` sorts entries, sets `mtime=0`, `uid=gid=0`, empty
`uname`/`gname`, normalises modes to `0755`/`0644`, writes `ustar` (no PAX
records) and invokes zstd at a fixed level on one thread. It packs the same
input twice and refuses to write an archive when the bytes differ
(`--no-self-check` skips that, which is not recommended).

Symlinks, hardlinks, special files, absolute names, `..`/dot components,
duplicate or Unicode-colliding names and payload members the manifest does not
declare are refused rather than packed.

**Compressor:** the `zstd` CLI (`--zstd`, then `/usr/bin/zstd`, then `PATH`).
There is deliberately no fallback encoder: any other encoder would change the
archive bytes, so the tool fails with an actionable message instead.

## Verification

`verify_release.py` refuses, in this order:

1. a sidecar that does not name this archive or whose digest does not match;
2. an archive containing an absolute path, a `..` component, a duplicate
   name, a symlink, a hardlink, a device/FIFO, an over-size member, or a
   decompression failure;
3. a bundle the manager refuses, a plan whose `trust` is not `unsigned`, or a
   plan without the `bundle.unsigned` H1 code;
4. a `manifest.json`/payload set that does not re-hash to what the manifest
   declares (including an undeclared file under `payload/`);
5. a `release.json` whose `trust` is not `unsigned`, whose 64-hex
   `catalog_sha256` does not match the catalog file beside it, or whose
   manifest, archive, version or payload list disagrees with the archive.

It writes only inside one throwaway directory and removes it afterwards
(`--keep` keeps it). The manager plan runs with a throwaway `SCOURGE_ROOT` /
`SCOURGE_FS_ROOT` and stub `systemctl`/`dbus-send` binaries, closed stdin and a
minimal environment, so no real service manager, sudo, network or target path
is reachable. For Battery 2.0.0's `requires: scourge.power-telemetry@1`, the
verifier seeds a minimal synthetic installed provider receipt in that throwaway
state only; the live manager still refuses to install or remove a package
without satisfying the capability ledger.

### Why a plan can be `deferred`

The battery bundle declares a hash-pinned `vendor-copy` system change: the
unit's own `/usr/bin/dbus-send` is copied by the manager, and SCOURGE never
ships those bytes. The manager's planner therefore needs the owner's own file
before it can decide anything. Pass it explicitly:

```sh
python3 tools/battery/build_release.py ... \
    --vendor-source /path/to/own/usr/bin/dbus-send --require-plan
```

Without a matching source the plan cannot run, and verification says so:
`verify_release.py` fails unless `--allow-plan-deferred` is given, and
`build_release.py` records `verification.plan: "deferred"` in `release.json`
and prints a warning. `--require-plan` makes the deferred case a failure. A
deferred release is transport-verified, **not** manager-verified: report it
that way.

## The carry set

`CARRY_MANIFEST.json` lists the first-party files the lane may carry: the
daemon source, the shared telemetry feed header
(`packages/common/power_telemetry_feed.h`), the package lane (manifest
builder, template, vendor pin, priors, catalog generator and catalog, adapter
QML, unit, tests), the adapter icons, the release tools, the two contract
schemas, and the licence, notice, `AGENTS.md` and platform documents.
`SECURITY.md` does not exist in this tree, so nothing is carried for it.

`publish_check.py` walks the manifest and fails on a missing entry, a stale
sha256/size, an extra tracked file inside a declared root, an untracked
carried file, a forbidden path (`input/`, `work/`, `out/`, `third_party/`,
the grandfathered OEM HomeScreen QML, `backup/`, the legacy patch scripts,
captures, keys/seeds, logs, images) and on OEM markers, private keys, seed
material or personal host paths inside a carried file. It prints one
PASS/FAIL line. Regenerate, never hand-edit:

```sh
python3 tools/battery/publish_check.py --manifest tools/battery/CARRY_MANIFEST.json --write
```

## Not in this lane

- Signing keys, keyrings and trust stores (a signed bundle stays optional).
- Any claim of VM or car validation.
- Any change to the package manifest schema or the adoption catalog schema.
