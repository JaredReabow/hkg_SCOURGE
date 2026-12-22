# SCOURGE packages

This directory is the home for SCOURGE's on-unit software. The canonical
build/install/verify/rollback and migration runbook is
[`docs/38-installation-and-migration.md`](../docs/38-installation-and-migration.md).
The manager-first lane is the target; the legacy USB lane is retained for the
historical car-validated build-5 install and for recovery/migration
prerequisites.

**Status honesty:** only historical stage-1 **build 5** is car-validated
firmware. Current-tree builds default to **build 6 WIP** and must not be
deployed as supported. The package-manager apply/repair path is not generally
car-validated. Recorded exceptions are scoped, not general: the
single-package `scourge-shot` utility evidence (2026-12-15) applies only to
the locally built 0.2.0→0.2.1 upgrade-bundle manifest sha256 `381cc679…` (see
`packages/scourge-shot/docs/STATUS.md`); the committed fresh-install manifest
sha256 `0b28af28…` remains `validation: offline-only` and its plans must keep
that disclaimer. Legacy `net-tools` evidence is recorded in `docs/07` and
`packages/net-tools/README.md`. The Tweaks split has only limited car evidence
for host 0.1.4 and core 0.2.4 (`docs/25`, `docs/38` §5). TOCTOU V0.7,
Unsigned V0.3, the V0.8 candidate and all migrations remain WIP or
experimental unless their own artifact evidence says otherwise. No arbitrary
"fresh image" is a validated release.

## Lanes

| Lane | Shape | Use | Status |
|---|---|---|---|
| Manager-first (schema 2) | `packages/<source>/manifest.json` + `payload/` (+ `manifest.sig` for a release bundle) | `scourge-pkg plan` / `apply` / `status` / `verify` / `remove` on a unit that already runs the manager | WIP except specific recorded artifacts; a car run needs signed bundles + provisioned trust (`docs/33`) |
| Legacy failsafe (build 5) | per-package `scripts/build_payload.sh` → `out/usb`, assembled by `compose.sh`, or `build_flat.sh` flat pair | Historical build-5 maintenance, restore/recovery, migration prerequisites, host tests | **Deprecated for new installs**; retained for existing build-5 recovery and tests. `compose.sh` / `build_flat.sh` print a deprecation warning. |

## Manager-first (schema-2) sources

A bundle contains only `manifest.json`, optional `manifest.sig` and the
declared `payload/`. The manifest is data; the manager performs the
enumerated operations, plans warnings, requires consent and writes receipts.
The manager binary is authoritative for parsing and planning.

| Source | Package id(s) | What / status |
|---|---|---|
| [`scourge-shot`](scourge-shot/) | `scourge-shot` | Live Weston screenshot CLI + host puller. The 2026-12-15 car evidence (v0.2.1 upgrade install/capture/pull/rotation) is limited to the locally built 0.2.0→0.2.1 **upgrade-bundle manifest** sha256 `381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23` with exact prior (single package; discloses owner unsigned-H1 devloop consent, root-mode H1 and CLI use of issue-#10 `SCOURGE_ASSUME_PARKED=1` dev override). The committed fresh-install manifest sha256 `0b28af2860090a76e8cdc636d69ea33056cb9353fc1ececfe8c793e6ee7c39b9` (`prior: absent`) remains `validation: offline-only`, was not car-tested, and its plans must keep that disclaimer; it is not car-validated. Not fresh-install/signed-release/general manager validation; see `scourge-shot/docs/STATUS.md` and `docs/38` §5. |
| [`power-telemetry`](power-telemetry/) | `power-telemetry` | Single passive reader; provides `scourge.power-telemetry@1`, loopback 8098 + Unix feed. WIP. |
| [`abrp`](abrp/) | `abrp` | Forwarder; requires `scourge.power-telemetry@1`. WIP; live send evidence in its README, full sign-off pending. |
| [`networking`](networking/), [`netbridge`](netbridge/), [`networking-ssh`](networking-ssh/) | same names | `networking` provides `ui.host.network@1`; the others require it (`networking-ssh` also requires `wifi.radio@1`). WIP. |
| [`tweaks-core`](tweaks-core/), [`tweaks-host`](tweaks-host/), `tweaks-*`, [`reboot`](reboot/) | `tweaks-core`, `tweaks`, modules, `reboot` | Split Tweaks backend/host/modules and independent Reboot (8092). `tweaks-core` provides `tweaks.core@1`; `tweaks` provides `ui.host.tweaks@1`; modules require both; `reboot` is independent. WIP: limited car evidence only — host 0.1.4 car-tested 2026-12-18 in host scope, core 0.2.4 parked-car debloat apply/remove/restore and narrowed two-plugin reboot 2026-12-16 (all-seven reboots hung; current core 0.2.5 / 2026-12-22 fixes host/VM-only). Split modules, migration/rollback and reboot remain car-pending; not general split validation. The seven `tweaks-debloat-*` plugins and `tweaks-dlt` are potentially unstable; **`tweaks-debloat-systemd-tune` is BREAKS UI LOAD — DO NOT USE**. |
| [`battery`](battery/package/) | `battery` | Schema-2 Battery 2.0.0 consumes `power-telemetry` (requires `scourge.power-telemetry@1`); legacy installer remains the build-5 lane. Only car-validated battery behaviour is the 2026-12-08 preheat run in READY/gear 5; 1.0.2 is offline/VM-only and not car-validated; 2.0.0 has only 2026-12-16 WIP status/feed smoke checks; formal validation pending. |
| [`wifi1b/package`](wifi1b/package/) | `wifi` | Schema-2 WiFi identity built from the frozen Wifi1b tree (`packages/wifi1b`); provides `wifi.radio@1`, ports 8093/2224. WIP/offline-tested, car-pending; signing key + owner static `dropbearmulti` are build inputs. See its README for fresh vs migrate profiles and the marker `/rw_data/wifi/.scourge-wifi-package`. |
| [`airplay`](airplay/package/README.md) | `airplay` / `airplay-owner-override` | Schema-2 draft bundles (WIP, experimental, not car-validated; 2026-12-16 bench issues); normal bundle runs UxPlay + supervisor and appears as the Networking host's AirPlay tab; legacy USB installer remains for old builds. See `docs/27` and its package README. |
| [`sigfree`](sigfree/) | `sigfree` | Protected platform package; image-baked in experimental releases. Build-5 eleven-stub evidence is separate from the unvalidated apply/repair/platform paths (`docs/25`). |

Exact package ids matter: the Tweaks host source directory is
`packages/tweaks-host/` but its package id is **`tweaks`**; the schema-2
**`wifi`** source is under `packages/wifi1b/package/`, while
`packages/wifi/` and `packages/wifi1b/` are legacy installers.

## Lifecycle (manager-first)

Follow the canonical runbook in
[`docs/38-installation-and-migration.md`](../docs/38-installation-and-migration.md):
§2 for manager/package build, generation switch, plan/consent/apply/verify,
the verified provider→consumer dependency order and rollback; §3 for the
migration decision matrix; §5 for validation boundaries and stop conditions.
Detailed builder steps and cwd/tool prerequisites are in `docs/38` §2.1 and
[`manager/README.md`](manager/README.md).

Critical constraints (do not duplicate the runbook here):

- **Clean checkout prerequisites (run from the repo root):** `bash`, `python3`,
  coreutils, `readelf`, `tar`; fetch the pinned builder-only Rust toolchain
  with `bash scripts/00_fetch_rust.sh` (offline seed: `--from-archive <dir>`).
  First manager build (`sh packages/manager/scripts/build.sh --fetch`) vendors
  crates into gitignored `third_party/rust/vendor/scourge-manager`; `build.sh`
  compiles with its own vendored Cargo config under
  `third_party/rust/build/scourge-manager` and `--offline`. `test.sh` is a
  separate Cargo invocation: it uses `CARGO_HOME=third_party/rust/cargo-home`
  and `CARGO_TARGET_DIR=third_party/rust/build/manager-host` without
  `--offline`, so it is **not guaranteed offline** (its cached crates or a
  registry are needed).
- Gitignored `config/update_gates.json` is **required before compiling**
  (`gates.rs` embeds it with `include_str!`) and for manager tests. Generate
  it offline with `python3 tools/gen_update_gates.py` (binary stubs; SMACK
  facet `record-at-build`, so DeSMACK operations refuse) or provision the SMACK
  stock hash from the owner's own decrypted stock tar with
  `python3 tools/gen_update_gates.py --stock-tar work/stock-plain.tar.gz`.
  The generator refuses to replace a provisioned table without `--stock-tar`;
  never commit the generated table or stock tar. Provisioned or offline
  generated gates are build inputs, not a validation claim.
- A bundle is data-only (`manifest.json`, optional `manifest.sig`, declared
  `payload/`); the manager plans warnings, requires per-warning consent and
  writes receipts. There is no wildcard acceptance, `--force` or generic
  package downgrade.
- A car release requires signed bundles and the provisioned trust key
  (`docs/33`). Unsigned bundles, `--allow-unsigned` and the disclosed
  `scourge-shot` CLI Park override are devloop-only history, not general car
  instructions (`docs/38` §5). Migrated receipts use the dry-run/consent
  inverse in `docs/38` §2.6.
- Recovery is `scourge-pkg recover` / the factory/reflashing rules in
  `docs/30-recovery-contract.md` and `docs/31-operations.md`; never clear a
  guard or marker by hand.
- The legacy `compose.sh`/`build_flat.sh` builders are deprecated for new
  installs (existing build-5 recovery/tests only). Their cleanup and recovery
  paths stay intact.

## Legacy sources and migrations

The following remain legacy build-5 USB lanes or historical migration tools;
they are not new manager packages:

| Source | Role | Status |
|---|---|---|
| [`wifi`](wifi/) | Legacy WiFi/CarPlay AP/SSH app (`wifi_daemon`, 8090, account `car`) | Legacy build-5 lane; WIP/host-tested; restore is `run_stuff_restore.sh`. Manager-first schema-2 `wifi` is under `wifi1b/package`. |
| [`wifi1b`](wifi1b/) | Legacy standalone/side-by-side CarPlay AP/client app (8093/2224) | Deprecated standalone/flat builder; retained for migration prerequisites and recovery. |
| [`tweaks`](tweaks/) | Legacy Tweaks monolith (includes old Reboot at 8091) and WIP split migration tooling | Historical/recovery; `tweaks/docs/SPLIT-MIGRATION.md`; the split packages are manager-first WIP. |
| [`java`](java/) | Headless Temurin 25 runtime under `/rw_data/java` | Legacy USB payload; VM-validated, car-pending; no schema-2 package yet. |
| [`migrate`](migrate/) | Quarantined historical legacy WiFi-removal tool | **HISTORICAL / UNSUPPORTED — do not build or run**; its script can continue after failed radio-Off or missing transaction-ledger evidence. STOP and preserve state. See `migrate/README.md` and `docs/38` §3.1. |
| [`net-tools`](net-tools/) | Legacy live installer attaching `scp`/`sftp`/`wget` to the legacy WiFi SSH core | Car evidence recorded in `docs/07`; offline-only follow-up pending; not a schema-2 package (no system path capability yet). |
| [`compose.sh`](compose.sh), [`build_flat.sh`](build_flat.sh) | Legacy combo and standalone/flat stick builders | **Deprecated for new installs**; retained for existing build-5 recovery, migration prerequisites and tests. They print a stderr deprecation notice and generated READMEs carry it. Do not remove their cleanup/recovery paths. |

See `docs/38` §3 for the migration decision matrix (old WiFi + Wifi1b,
Wifi1b→`wifi`, Tweaks monolith split, Battery A2, A1 adoption) and §4 for
the legacy build-5 deprecation details. Recovery is `docs/30` + `docs/31`;
never clear guards or markers by hand. The manager OEM layout capture
requirements are in [`manager/README.md`](manager/README.md).
