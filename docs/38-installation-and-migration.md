# 38 — Installation and migration: manager-first package lifecycle

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware
`NE_E.EUR.S5W_L.001.001.260128` (EU).

**Status: manager-first runbook; the manager apply/repair path is not generally
car-validated.** Only the historical stage-1 **build 5** firmware image is
car-validated (`docs/03`–`docs/05`, `docs/17`). Current-tree builds default to
**build 6 WIP** (`config/messages.json`, 26 locales; the builder and verifiers
no longer reproduce build 5's retired `config/message.txt`) and are not
car-validated. A build-6 output never matches the build-5 hash table and must
not be deployed as supported. TOCTOU V0.7 and Unsigned V0.3 are built and
VM-booted, not car-validated. `config/v0.8-candidate.lock` records one
VM-qualified candidate only; it is not a car validation. There is **no blanket
"fresh image" claim** in this document: only an exact, owner-supplied image
with its own recorded identity and owner manual parked-car acceptance counts.
Preflight or VM PASS is not that acceptance, and no automatic A/B fallback is
assumed.

This page is the entry point for building, installing, verifying, migrating
and rolling back SCOURGE packages. It separates the manager-first lane from the
legacy build-5 USB lane. Details stay authoritative in:

- `docs/25-package-platform.md` — schema-2 contracts, capability relations,
  scopes, warnings, adoption and A2 `migrate`/`remove_migrated`;
- `docs/26-ui-contributions.md` — host/adapter/UI contribution contract;
- `docs/30-recovery-contract.md` — mutation guard, journal replay and factory
  fallback;
- `docs/31-operations.md` — audit, support bundle, health and the symptom →
  command recovery runbook;
- `docs/33-car-validation-runbook.md` — host-only preparation for the
  eight-package signed car-day validation on a supplied manager image;
- `packages/<name>/README.md`, `SPEC.md` and tests — each package's exact
  contents, build gates and evidence.

## 1. Choose the lane first

| Current state | Lane | Rule |
|---|---|---|
| Historical build-5 car (the only car-validated firmware) | Legacy build-5 / failsafe | Use the build-5 runbook (`docs/03`–`docs/05`) and its legacy packages; retain its restore/recovery scripts. This is not the lane for new manager packages. A current-tree build is build 6 WIP and must not be substituted for a build-5 artifact. |
| Build 6 | WIP only | Offline-validated message refresh only. No known-good table of its own, no car acceptance yet, and **not a supported install/deployment**. Only an owner-approved parked/off-road controlled WIP validation run under §5 is allowed after recording the artifact's own hashes and a recovery plan; permission to test is not support, acceptance or release approval. |
| TOCTOU V0.7 / Unsigned V0.3 | Experimental image | Built, preflight-verified and VM-booted only. `packages/manager/scripts/stage_overlay.sh` is for release image staging, not a package-install command. Not car-validated. |
| V0.8 candidate / another manager-bearing image | WIP manager lane | Only if the exact image/vendor prerequisite and identity are supplied and accepted by the owner. The V0.8 lock is VM-qualified, not car-validated. Do not assume an arbitrary fresh image has the manager, the five adapter-host QML files, an OEM layout capture or the eight signed bundles. |
| Unit already running the manager | Manager-first | Build/verify bundles and the manager, plan/apply/verify/remove/rollback as in §2 and §3. Car runs require signed bundles, provisioned trust and the `docs/33` evidence procedure. |
| Legacy install that must change | Migration | Use the decision matrix in §3; migrations are separate, hash-gated, mostly offline/fake-root-validated only. |
| No manager and not build 5 | Stop | There is no supported "install the manager onto stock/build-5" package path here. Do not repurpose a legacy combo/flat stick. An owner image decision (with its own acceptance) is outside this runbook. |

Own hardware only, parked and off-road (AGENTS rule 1; `docs/12`). Never
bypass a hash, manifest, inventory, preflight, park or consent gate. For a
car, a plan with `trust: unsigned` is a stop; do not add `--allow-unsigned`.
Unsigned bundles and `--allow-unsigned` are host/VM-local devloop escapes
documented in `docs/25` and §2.2 here, not the supported car-release path
(`docs/33`) and not a car instruction. `docs/32-car-devloop.md` retains the
2026-12-15 `scourge-shot` car record only as historical disclosure (unsigned-H1
consent plus the issue-#10 CLI Park override, §5); it no longer provides
override run instructions and is not permission to bypass the Park/signature
gates.

## 2. Manager-first build, install, verify and rollback

### 2.1 Build the manager (builder side)

Run the commands from the repository root; the scripts resolve their own repo
root, but the documented relative paths and generated files assume the root
cwd. A clean checkout has no gitignored `third_party/`, no `work/`, and no
`config/update_gates.json`. Builder tools: `bash`, `python3`, standard
coreutils (`sha256sum`, `md5sum`), `readelf`, `tar`; fetching the pinned Rust
toolchain uses `curl` or `wget` (or `bash scripts/00_fetch_rust.sh
--from-archive <local-dir>` for an offline seed). Provisioning/build status:

- `config/update_gates.json` is gitignored and **must be generated before
  compiling** (`scourge-core/src/gates.rs` embeds it at compile time with
  `include_str!`; a clean checkout cannot compile the manager or run its tests
  until it exists); `build.sh` also copies it to
  `out/share/update_gates.json` and `test.sh` checks its parity. Generate it
  offline with
  `python3 tools/gen_update_gates.py`: this produces the binary-stub table
  with the SMACK facet unprovisioned (`record-at-build`; DeSMACK operations
  refuse until a stock hash is provisioned). For a provisioned table, pass the
  owner's own decrypted stock tar with
  `python3 tools/gen_update_gates.py --stock-tar work/stock-plain.tar.gz`
  (needs `tar`; records the SMACK stock hash). The generator refuses to
  replace a provisioned table without `--stock-tar`. Never commit the
  generated table or the stock tar. Neither generated state makes any lane
  car-validated.
- The pinned Rust toolchain lives in gitignored `third_party/rust/`; run
  `bash scripts/00_fetch_rust.sh` once on a clean builder checkout. The first
  `build.sh --fetch` vendors crates into `third_party/rust/vendor/scourge-manager`
  (may need registry access or a populated cache); `build.sh` compiles with
  its own vendored Cargo config under `third_party/rust/build/scourge-manager`
  and `--offline`. Reuse existing `third_party/` for an offline build.
  `scripts/test.sh` is a separate Cargo invocation: it sets
  `CARGO_HOME=third_party/rust/cargo-home` and
  `CARGO_TARGET_DIR=third_party/rust/build/manager-host` and runs
  `cargo test --workspace --locked` **without** `--offline`; it does not reuse
  `build.sh`'s vendor config and is not guaranteed offline (provide its cached
  crates in that `CARGO_HOME` or registry access).

```sh
bash scripts/00_fetch_rust.sh                 # if the pinned toolchain is absent
python3 tools/gen_update_gates.py             # or --stock-tar <owner stock tar>
sh packages/manager/scripts/build.sh --fetch  # first build vendors crates
sh packages/manager/scripts/build.sh          # static-musl bins + records
sh packages/manager/scripts/test.sh           # host tests; needs gates; not guaranteed offline
```

Outputs under `packages/manager/out/`:

| Path | Use |
|---|---|
| `bin/{scourged,scourge-pkg,scourge-launch,scourge-term,scourge-micomd,scourge-logd}` | static-musl binaries |
| `generation/` | hash-pinned candidate tree for `scourge-pkg self install` / `self apply` |
| `factory/` | image-baked factory/recovery tree |
| `systemd/`, `share/update_gates.json`, `manifest.sha256`, `manager.json` | image overlay inputs and integrity records |

`sh packages/manager/scripts/stage_overlay.sh toctou-v0.7 <out>` (or
`unsigned-v0.3 <out>`) stages experimental release-image overlays, not a
package install and not a build-5 rebuild; the V0.7 overlay needs an owner
`SCOURGE_UI_OVERLAY` or `SCOURGE_STOCK_QML` (or a staged
`work/stock-plain.tar.gz` to derive it). Both remain car-unvalidated.

### 2.2 Build a schema-2 package bundle (builder side)

A manager package bundle is only:

```text
manifest.json       schema-2, data-only; no arbitrary install scripts
manifest.sig        required for a car release (signing is external, docs/25)
payload/            files listed in the manifest; nothing undeclared
```

Use the package's own documented build (the commands differ per package; do
not invent a common `make bundle` target):

| Package / source | Build / verify entry |
|---|---|
| `scourge-shot` | `make -C packages/scourge-shot verify`; `make -C packages/scourge-shot bundle` → `out/bundle/scourge-shot` (committed fresh manifest `0b28af28…`, `validation: offline-only`); upgrades: `make -C packages/scourge-shot bundle-upgrade PRIOR=<installed-sha256>`; see §5 for the validated upgrade-manifest hash |
| `power-telemetry` | `sh packages/power-telemetry/scripts/build_bundle.sh` → `out/bundle/power-telemetry`; `make -C packages/power-telemetry test` |
| `abrp` | `THIRD_PARTY_DIR=<path> sh packages/abrp/scripts/build_bundle.sh` (needs the pinned Rust toolchain); `make -C packages/abrp test` |
| `netbridge`, `networking`, `networking-ssh` | each package's `scripts/build_bundle.sh` and `README.md` |
| `battery` (managed; `packages/battery/package/`) | `python3 packages/battery/package/generate_manifest.py --out <dir>` for the manifest; signed `SCOURGE_SIGNING_KEY=<owner seed> SCOURGE_KEY_ID=<key-id> python3 packages/battery/package/build_bundle.py --out <bundle>.scpkg` (a real build runs `make -C packages/battery/src` and enforces a static ELF); owner key never committed. WIP/car-pending (only 2026-12-08 preheat behaviour plus 2026-12-16 WIP status/feed smoke); see its README. |
| `airplay` (`packages/airplay/package/`) | builds the draft `.scpkg` bundles via `packages/airplay/scripts/build_scpkg.py` after `packages/airplay/scripts/build_uxplay.sh` (needs docker/podman), `packages/airplay/scripts/build_rust.sh --fetch` (pinned Rust toolchain) and `packages/airplay/scripts/build_helper.sh` (`SCOURGE_ROOTFS=<owner extracted 260128 rootfs>`); sign with `SCOURGE_SIGNING_KEY=<pem>`; outputs under `packages/airplay/out/scpkg/`. WIP/experimental, not car-validated; the separate `airplay-owner-override` variant is H1/unsafe classified. See its README. |
| schema-2 `wifi` | builds from `packages/wifi1b/package/` with owner static `dropbearmulti` and signing key; `cd packages/wifi1b/package && make test`; see its `README.md` and `package.json` for fresh vs migrate profiles |
| Tweaks split packages (`tweaks-core`, `tweaks`, modules, `reboot`) | each has `manifest.json` plus `scripts/build_payload.sh` where applicable; the shared manager fixture in `packages/common/test_tweaks_platform_plan.py` stages payloads and validates/apply-removes the set. Limited car evidence exists for host 0.1.4 and core 0.2.4 only (§5); current core 0.2.5 fixes and the modules/reboot/split migration remain WIP. There is no shipped universal bundle builder for every module; see per-package README/SPEC. |
| `sigfree` | protected platform lane, see `docs/25`; not a normal combo/package install |

Rules for every package:

- Build and verify tests on the host first: package tests, the relevant
  `packages/common/test_*` conformance/plan tests, and `scourge-pkg plan` on a
  signed release bundle when a manager binary is available. The manager is the
  authoritative parser/validator; stale hashes are a stop.
- The pinned static-musl toolchain and per-package gates (for example
  `readelf`/`file` static checks, QML vendor parser, size caps, manifest
  conformance) apply before anything reaches a stick or car.
- **Signing, key generation, trust-key provisioning and publication are
  external Package Management work** (`docs/25`). Never commit keys, OEM
  payloads or trust directories. A car run requires a verified signature
  (`trust: signed:<key-id>`) and the matching public key provisioned under
  `/rw_data/scourge/trust/` by the release process.
- `--allow-unsigned` / unsigned test bundles are local host/VM test escapes
  only; they are not release output and not the supported car-release path
  (`docs/33`). The single disclosed `scourge-shot` upgrade-bundle devloop
  exception is recorded in §5; it is not a general instruction.

### 2.3 Switch a manager generation (manager-first update/rollback)

On a manager-bearing unit, the selector is one symlink to a verified
generation under `/rw_data/scourge/state/versions/`; the image-baked factory
tree at `/app/share/scourge/factory` is the fallback. The unit files are
fixed by the image; a candidate that adds, drops or renames a unit is refused.

```sh
scourge-pkg self status --json        # selection, current, factory pins, fence, journal, degraded
scourge-launch --ready                # readiness probe: exit 0 ready / 2 not ready

# Fenced handoff: verify/publish, drain jobs, rename selector, restart fixed units.
scourge-pkg self apply <generation-dir> --approve
# Publish/select without a restart (staging/repair; restart=pending).
scourge-pkg self install <generation-dir> --approve

# Handoff is not committed until a healthy record matches its handoff id.
scourge-pkg self healthcheck
# Return the selector to the previous verified generation (no service restart).
scourge-pkg self rollback --approve
# Return the selection to the image-baked factory tree (normally via the
# rollback unit after a failed healthcheck; explicit owner action is logged).
scourge-pkg self revert --approve --reason "<reason>"
```

What the contract guarantees (`docs/30`):

- `self apply` writes the fence/journal and switches the selector atomically.
  It refuses a non-empty job queue; drain jobs first. The fence stays held
  until a matching healthy record commits.
- On images that install and enable the healthcheck unit, the boot probe runs
  the factory `scourge-pkg` with a 120 s readiness clock. Three boot attempts
  that never report healthy revert that generation to the factory tree and
  record `state/manager/degraded.json`. Counters are per
  `(generation, boot_id)`.
- `self rollback` selects the previous verified generation and leaves
  `restart=pending`; it does not restart services. `self revert` drops the
  selector to the factory tree. Recovery/replay happens through the normal
  recovery commands, never by editing the selector, journal or fence by hand.
- Everything in this lane is host/VM-tested, not car-validated; systemd-live
  rotation on a real image is still unproven (`docs/30` §7).

### 2.4 Install and verify package bundles

Prerequisites for a manager-bearing car run: the manager is healthy; the
firmware/arch/`manager_min` match; the target is parked with a fresh vehicle
state; the exact signed bundles and trust key are supplied; free bytes/inodes
pass preflight; the owner has an owned, non-empty OEM layout capture
(`/rw_data/scourge/ui/oem_layout.json`) validated with
`python3 packages/manager/scripts/oem_layout.py --validate <capture>` (or the
installed copy) and its hash checked against the capture taken from the car;
and the `docs/33` preflight passes. A synthetic or absent capture is never a
car capture (`packages/manager/README.md`; `docs/33` §3).

For each package, in dependency order (see §2.5), capture evidence:

```sh
# Read-only plan. Inspect files, services, compatibility, trust and warnings.
scourge-pkg plan <bundle-dir> --json

# Owner-approved apply. Pass the plan's exact consent_fp and accept each Hard
# warning by its code or ID; H1 warnings also need --confirm-h1.
scourge-pkg apply <bundle-dir> --approve \
  --consent-fp <plan-consent-fp> \
  --accept-warning <hard-warning-code-or-id> [--confirm-h1]

# Verify the receipt and the installed bytes; record both JSON documents.
scourge-pkg status <package-id> --json
scourge-pkg verify <package-id> --json
scourge-pkg list --json
```

Rules:

- A changed plan, bundle, trust decision, registry revision, firmware, Park
  state or live state invalidates consent (`409 stale_plan` / stale consent):
  re-plan; never reuse the old `consent_fp`.
- There is no wildcard warning acceptance. Soft warnings are disclosure only;
  mechanical conflicts (`duplicate destination/tile/control`, missing
  capability, prior/ownership mismatch, unknown system change) have no
  override.
- The HTTP API exposes the same plan/apply semantics and optional detached
  jobs (`POST /jobs`, `GET /jobs/{id}`); the CLI apply is synchronous. If jobs
  are used, poll to completion and record the job document; a state change
  mid-job stops rather than auto-replays.
- Car run evidence follows `docs/33` §9: plan, `plan_id`, `consent_fp`,
  accepted warning IDs, receipts and verify/status JSON. Do not publish
  screenshots, keys, SSIDs or `/rw_data` credentials.
- After the batch, follow the `docs/33` clean reboot and post-reboot
  `status`/`verify`/service checks. A package with `requires_reboot` or a
  service that cannot be verified is not called finished until that check is
  recorded.

### 2.5 Dependencies and install order

Install providers before consumers and remove dependants first; the planner
blocks a missing capability or refused provider removal. Current capability
graph (verified against the manifests):

| Provider | Provides | Consumed by |
|---|---|---|
| `power-telemetry` | `scourge.power-telemetry@1` | `battery` 2.0.0, `abrp` |
| `tweaks-core` | `tweaks.core@1` | `tweaks` host and every `tweaks-*` module |
| `tweaks` (source dir `tweaks-host`) | `ui.host.tweaks@1` | Tweaks modules and debloat plugins |
| `networking` | `ui.host.network@1` | `netbridge`, `networking-ssh` |
| schema-2 `wifi` | `wifi.radio@1` | `networking-ssh` |
| `reboot` | none (independent) | — |

Practical orders:

1. `power-telemetry` → `battery` 2.0.0 → `abrp` (if both are wanted).
2. `tweaks-core` → `tweaks` → `tweaks-night-mode`, `tweaks-deep-red`,
   `tweaks-disclaimer`, `tweaks-auto-dst`, `tweaks-ota-block`, `tweaks-dlt`,
   `tweaks-debloat-*` → `reboot` may be installed at any point.
3. `networking` → schema-2 `wifi` (when used) → `netbridge` /
   `networking-ssh`.
4. `scourge-shot` is a standalone task package (no tile/service/requires).

WIP cautions: `tweaks-dlt` and the debloat plugins are WIP/potentially
unstable; `tweaks-debloat-systemd-tune` is **BREAKS UI LOAD — DO NOT USE**
(`docs/25` §2.6.1). AirPlay is experimental (`docs/27`). Java, net-tools and
the legacy Tweaks/Battery/WiFi installers are legacy lanes, not schema-2
prerequisites.

### 2.6 Remove, rollback and recovery (do not skip)

There is no generic "downgrade bundle" command. Choose the rollback that
matches the layer:

- **Package rollback:** `scourge-pkg remove <package-id> --approve` in reverse
  dependency order. Each receipt restores its recorded prior files, modes,
  owner data and prior service state; a required provider is blocked until
  dependants are removed. Verify the affected hashes/services afterwards.
- **Migrated receipt removal:** removing a package installed by A2 `migrate`
  is an ordered inverse, not a plain removal. First run the read-only dry run
  `scourge-pkg remove <package-id> --json`; an approved removal must pass
  `--approve --consent-fp <fp>` and every `--accept-warning` (plus
  `--confirm-h1` for H1) from that dry run. Generic and migrated removals are
  distinct in `docs/25` §4.2; `remove_migrated` remains WIP/internal until
  the adoption undo journal lands.
- **Transaction failure:** `scourge-pkg recover` is the only repair for
  exit 17 (`transaction-pending`) and exit 18 (`recovery-required`); there is
  no `--force` and no override flag. `state/recovery.marker` clears only after
  verified recovery. See `docs/30` §3 and `docs/31` §7.1–7.2.
- **Manager handoff failure:** inspect with `scourge-pkg self status --json`
  and `scourge-launch --ready`; repair/replay with `scourge-pkg recover`.
  `self healthcheck` commits only a matching healthy record; `self rollback`
  returns to the previous verified generation; the image-baked factory tree
  is the fallback after three failed boots. Run `docs/31` §7.3–7.5 rather than
  hand-editing state.
- **Image rollback:** only an owner-supplied, exact image reflash plus the
  documented `/rw_data` backup. Do not assume the unit has an automatic A/B
  slot or that a different "fresh" image is equivalent. A rollback-incomplete
  or failed-recovery result is a loud failure, never success.

Keep all backups, receipts, audit files and recovery units; do not delete
`/rw_data/scourge/state`, `/rw_data/<package>/backup*`, the factory tree or
the failsafe/restore scripts while diagnosing. Day-2 evidence: `docs/31`.

## 3. Migration decision matrix

All migrations below are **hardware/car-pending unless stated** and are
separate from a fresh package install. Do not run a migration tool on a unit
with an unexpected receipt, marker or inventory; capture the evidence and
stop. Signed release bundles, owner-owned catalogs and backup chains are
owner-supplied; never invent hashes.

| Existing state | Goal | Tool and shape | Status / limits |
|---|---|---|---|
| Legacy WiFi + Wifi1b installed (with Battery/Tweaks/Reboot) | No supported migration path | **QUARANTINED — do not build or run `packages/migrate`.** See §3.1 and `packages/migrate/README.md` | Historical unsupported tool; its script can continue after failed verified-off or missing transaction-ledger evidence. **STOP** and preserve state; no supported replacement is provided. |
| Wifi1b only (or Wifi1b beside no old WiFi) | Schema-2 `wifi` package (adapter UI, `wifi.radio@1`) | Legacy driver `sh packages/wifi1b/package/migrate/wifi_migrate.sh --dry-run --payload <bundle>/payload` then `--approve`; rollback `--rollback --approve` | WIP/offline/fake-root only; refuses old WiFi present; snapshots/renames data, account (`wifi1b`→`wifi`), unit, drop-ins and QML; marker `/rw_data/wifi/.scourge-wifi-package`; rollback restores Wifi1b only, never old WiFi. The schema-2 manager `wifi-namespace-migrate` composite is implemented/tested offline but remains car-pending; A1 adoption alone does not represent Wifi1b's host QML/drop-ins/accounts (`docs/25` §5). |
| Old WiFi only (no Wifi1b) | No supported migration path | **STOP and preserve state** (`docs/25` §5, `docs/38` §3.1). Do **not** build or run `packages/migrate` (quarantined in all cases). | No legacy restore path is a supported migration to schema-2 `wifi`; historical restore/recovery scripts remain in the tree for existing installs, but no supported old-WiFi removal or conversion path is provided. Both old WiFi and schema-2 `wifi` use `/rw_data/wifi` and `wifi-daemon.service` with different accounts (`car` vs `wifi`); do not improvise a conversion. |
| Legacy Tweaks monolith (includes bundled Reboot at 8091) | Split into `tweaks-core`, `tweaks` host, module packages and independent `reboot` (8092) | `python3 packages/tweaks/migration/tweaks_split_migrate.py --spec <spec.json> [--approve] [--rollback]`; spec/catalog/backup requirements in `packages/tweaks/docs/SPLIT-MIGRATION.md` | WIP; only synthetic manager test (`tools/vm/tests/test_tweaks_split_migration.py`), no real catalog, stock backup or OEM layout in repo; not VM/vendor-Qt/car-validated. Marker `/rw_data/tweaks/.scourge-split-v1` blocks updated legacy restore; old already-built restore media may not honor it. |
| Legacy Battery (1.x / pre-split) | Managed schema-2 `battery` 2.0.0 consuming `power-telemetry` | Manager A2 `scourge-pkg migrate --legacy <id> --bundle <dir> --catalog <json> --catalog-sha256 <hex> [--restore-source <path> --restore-sha256 <hex>] --json`, then approve per warnings; requires a schema-2 captured catalog with `host_variants[]` and `power-telemetry` installed before apply. | A2 `migrate` implemented/offline-tested, car-pending; the shipped Battery catalog example has `host_variants: []`, so a real restore variant is owner-captured; `remove_migrated` inverse is WIP/internal (`docs/25` §4.1–4.2). |
| Any catalogued legacy install (exact captured inventory only) | Register a managed receipt without installing | `scourge-pkg adopt <legacy-id> [--approve] [--json]` with owner-generated schema-2 `legacy_catalog.json` | A1 adoption does not install/start anything; requires exact complete captured set, quiesced legacy service and exact `/rw_data` inventory; A1 removal restore labels/links are not journaled yet (WIP/internal, `docs/25` §4). Not a substitute for Wifi1b's A2 surfaces or the Tweaks multi-root split. |
| Already-managed package / fresh manager image | Install or upgrade a signed bundle | §2.4: `plan` → consent → `apply` → `status`/`verify`; upgrades use exact `prior` hashes or `installed` receipts | Manager apply/repair generally WIP; manager-lane car evidence is limited to `scourge-shot` 0.2.1 upgrade-bundle manifest `381cc679…` (fresh manifest `0b28af28…` remains offline-only) and the limited Tweaks host 0.1.4/core 0.2.4 evidence in §5; neither is general validation. Version 2.0.0 Battery still requires `power-telemetry`. |
| No legacy install | Fresh manager install | §2.4 | Do not run any legacy migration or old restore stick. A non-empty real OEM capture is still required for layout. |

For an approved A2 `migrate`, repeat the dry run's exact `--consent-fp` and
accept every Hard warning with `--accept-warning <code|id>` (plus
`--confirm-h1` for H1); there is no wildcard. The `remove_migrated` inverse is
similarly a dry run first, then the same consent flags. Run the manager's
`verify`/`status` and record the receipt.

### 3.1 `packages/migrate` — QUARANTINED historical tool (do not run)

`packages/migrate` is a historical legacy build-5 USB migration artifact and is
**quarantined as unsupported**. Do not build, copy, distribute or run it on a
vehicle; its historical builder and packager are mothballed and refuse new
packaging, while historical runner/restore sources remain for audit. Its
`scripts/run_stuff_migrate.sh` does not fail closed before destructive steps:

- **No verified radio-off → STOP.** If a WiFi daemon does not report
  `mode=off` and `wlan_on=false`, the script logs a warning, forces `wlan0`
  down (`radio_forced=1`) and continues. A forced interface-down is not
  verified radio-off. Stop before authorizing or continuing any migration;
  never treat the script's warning or forced-down path as a passed check.
- **Missing transaction ledger/evidence → STOP.** If WiFi's own transaction
  ledger (`/rw_data/wifi/backup/latest/transaction/files`) is missing or
  unreadable, the script logs a warning and continues toward deleting the
  known WiFi unit and other destructive steps. That is not rollback or
  ownership evidence. Stop whenever the ledger or any required evidence is
  missing, incomplete or unverified.
- The script also continues with other warnings rather than enforcing a
  fail-closed gate. Passing its offline/fake-root tests or manifest checks is
  not permission to run it and does not establish safety.

No build, install, apply or migration invocation is provided here. The
historical build inputs (recorded for audit only, not a procedure) were
owner-supplied `SCOURGE_ROOTFS` pointing at the extracted matching 260128
vendor rootfs with vendor glibc/PCL for Tweaks and `SCOURGE_DROPBEAR` pointing
at static `dropbearmulti` for Wifi1b. Any historical artifacts under
`packages/migrate/out/` are not deployment media and must not be used.

Preserved restore behavior (reference only): `run_stuff_restore.sh` is
intentionally a one-way no-op and does not restore old WiFi. To get WiFi back,
use the original WiFi-bearing bundle and install WiFi before Wifi1b. Do not
reuse any migration stick after a schema-2 `wifi` marker exists
(`/rw_data/wifi/.scourge-wifi-package`). The script, restore helper and
fake-root tests remain unchanged for audit; there is no supported migration
from this tool.

### 3.2 Package names that matter

Do not conflate legacy and manager identities:

- `packages/wifi` is the **legacy** WiFi/Wireless-CarPlay/SSH USB app
  (`wifi_daemon`, 8090, account `car`). The schema-2 package id is **`wifi`**
  at `packages/wifi1b/package/` (WIP, ports 8093/2224 from `package.json`;
  provides `wifi.radio@1`), built from the frozen Wifi1b tree; its account is
  `wifi`. Only `/rw_data/wifi` and `wifi-daemon.service` names overlap between
  old WiFi and schema-2 `wifi` — the accounts do not (`car` vs `wifi`). The
  legacy `packages/wifi1b` installer keeps id/surface `wifi1b` (8093/2224,
  account `wifi1b`).
- The Tweaks host package id is **`tweaks`**; its source directory is
  `packages/tweaks-host/`. The old monolith lives in `packages/tweaks/` and
  includes the old Reboot endpoint at 8091; the independent package is
  **`reboot`** on 8092.
- `power-telemetry` is the feed provider; `abrp` and `battery` 2.0.0 consume
  it. `scourge-shot` is a standalone manager task. `packages/migrate` is a
  quarantined historical migration tool, not a managed package id and not a
  supported path.
- `sigfree` is protected/platform-owned; the eleven-stub normal-USB update
  path is car-validated in build 5, while the DeSMACK post-boot effect is
  still pending measurement (`docs/08` §gate 6). Do not present V0.7/V0.3/
  package-manager `sigfree` as car-validated.

## 4. Legacy build-5 lane and deprecated builders

The following are **deprecated for new installs**:

- legacy standalone package USB trees built with
  `packages/<name>/scripts/build_payload.sh` (Battery, legacy WiFi, legacy
  Tweaks, Java, etc.);
- **combo sticks** built with `packages/compose.sh`;
- the **flat/standalone** Battery + Tweaks/Reboot + Wifi1b bundle built with
  `packages/build_flat.sh` (`out/appcombo-flat/`).

They are retained for historical build-5 maintenance/recovery, existing
restore/diagnostic scripts, historical migration artifacts (for example the
Tweaks no-WiFi base and Wifi1b payload referenced by the quarantined
`packages/migrate` audit copy) and their host tests. Do not create a new car install with them. `packages/compose.sh` and
`packages/build_flat.sh` print a deprecation warning and their generated
`README.txt` carries that notice; do not remove their recovery paths or
shared helper/cleanup logic while the legacy lane is still needed.

Legacy restore remains per package (`run_stuff_restore.sh`, `MODE=restore`, or
`run_stuff_diag.sh` for read-only diagnostics); the combo builder runs
selected restores in reverse order. Firmware updates can revert `/app` and
`/etc/systemd/system`: re-run the matching legacy installer only when you are
deliberately maintaining a build-5 install, and never claim that restores a
new image or manager state. The failsafe loader and `updater_guard.sh` stay
byte-frozen for build-5 known-good hashes; do not edit them to "fix" a combo
or migration (docs/03, docs/06).

Java 25 remains a legacy USB runtime payload (`packages/java`, VM-validated,
car-pending; no schema-2 package yet). `net-tools` remains a legacy live
installer riding the legacy WiFi SSH core; its single-package car evidence is
not general manager validation.

## 5. Validation boundaries and stop conditions

- **Car-validated:** stage-1 **build 5** artifacts against the docs/03 table
  and the documented owner parked-car acceptance (docs/03–docs/05, docs/17).
  The single-package `scourge-shot` 2026-12-15 upgrade
  install/capture/pull/rotation evidence is limited to the locally built
  0.2.0→0.2.1 **upgrade-bundle** manifest sha256
  `381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23`
  (exact prior hash; payload
  `da7ba9c239d7b83062ddf31c3c650fb6b6f8bfc1bd112df94e58dfc18b0cba1f`). Its
  record discloses the owner's unsigned-H1 devloop consent, root-mode H1 and
  that the CLI needed the issue-#10 `SCOURGE_ASSUME_PARKED=1` dev override
  while parked/off-road (`packages/scourge-shot/docs/STATUS.md`). That is
  single-package evidence and a disclosed one-off, not fresh-install,
  signed-release or general manager validation, and not an instruction to
  repeat the devloop. The committed **fresh-install** manifest sha256
  `0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9`
  (`prior: absent`) still declares `validation: offline-only`, was not the
  car-tested artifact, and plans from it must keep the
  `validation-not-car`/`missing-car-evidence` Soft disclosures; it is not
  car-validated. net-tools legacy install/SCP/SFTP/HTTP evidence as recorded
  in `docs/07` and `packages/net-tools/README.md` (offline-only follow-ups
  noted). Battery has only the 2026-12-08 preheat behaviour (READY/gear 5) and
  the 2026-12-16 2.0.0 WIP status/feed smoke deployment; no 1.0.2 or 2.0.0
  validation claim. Outside these recorded scopes, nothing else on this page
  is car-validated.
- **Limited car evidence for the Tweaks split (not general validation):** the
  `tweaks` host 0.1.4 was car-tested 2026-12-18 in host scope only (managed
  0.1.3→0.1.4 upgrade succeeded, AppHomeScreen restarted, 10 min DLT showed
  no errors, tile/page rendered). `tweaks-core` 0.2.4 had limited parked-car
  debloat evidence 2026-12-16 (apply/remove, control API, exact restore and a
  narrowed two-plugin clean reboot; all-seven reboots hung at the logo), not
  general split validation; current core 0.2.5 / 2026-12-22 fixes are
  host/VM-only. Split modules, split migration/rollback, debloat/DLT,
  `reboot` and full split car validation remain WIP/pending;
  `tweaks-debloat-systemd-tune` is **BREAKS UI LOAD — DO NOT USE**.
- **WIP / offline / VM only:** build 6 (controlled WIP validation only under
  this section's owner-acceptance rule, never supported), TOCTOU V0.7,
  Unsigned V0.3, V0.8 candidate, manager generation switching, schema-2
  package fresh-install/apply/remove generally (beyond the limited recorded
  scopes above), A1 adoption, A2 `migrate`/`remove_migrated`, migrations in
  §3 (except any artifact named with its own recorded validation).
  Preflight/VM PASS does not prove on-car behavior or recovery.
- **Owner acceptance:** a new build or package release needs its own recorded
  artifact hash table/hashes where applicable and owner manual parked-car
  acceptance of the recorded result for that exact artifact before it is
  called validated or released. An owner-approved, parked, off-road controlled
  WIP validation run is allowed after recording the artifact's hashes and an
  owner-approved recovery plan, but the result stays labelled WIP; permission
  to test is not acceptance or release approval. Never write "current",
  "fresh" or "latest" as a substitute for an artifact hash.
- **Recovery:** factory fallback applies only to the manager-generation lane
  inside an image that actually ships the factory tree and recovery units;
  per-package rollback is receipt/journal-based; image rollback is an
  owner-supplied reflash. Do not assume automatic A/B, do not hand-clear
  guards, and treat `rollback-incomplete`/failed recovery as a stop.

Stop and report instead of improvising on any hash/pin/integrity mismatch,
missing capture/trust key/signature, stale consent, unresolved warning,
unexpected path/unit, pending/recovery/fence refusal, failed verification or
evidence gap. Link the failure to the exact command output and artifact
identity; preserve the backup, marker, journal and recovery paths for the
owner.
