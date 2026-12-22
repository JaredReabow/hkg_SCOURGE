# 17 — Unsigned normal-USB update: CONFIRMED

STATUS: **car-confirmed 2026-11-15.** A custom 260128 rootfs was installed
through the ordinary head-unit updater (`Settings > General > Software
Update > Update via USB`) from an exFAT flash drive. No TOCTOU rig, no race,
no partition write from userspace.

TARGET: Ioniq 5 Gen5W_L (Linux), firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

**Scope and stop warning:** the car confirmation applies only to the exact
historical **build-5** artifacts below. Current-tree build 6 WIP cannot
reproduce them; V0.7, V0.3 and package-manager paths are not car-validated.
A real ELF/hash/pin/gate mismatch stops (verified `.ver` package-map variant
warning excepted — [AGENTS rule 4](../AGENTS.md)); offline preflight is not car
validation, recovery proof or release approval. See
[docs/03](03-stage1-build.md) for build status, manual acceptance and
controlled-validation rules. Package users: [docs/38](38-installation-and-migration.md);
AltUI: [docs/39](39-altui.md).

## What the image contains

Historical stage-1 **build 5**: the four patched binaries with **eleven
stubs**, plus the persistent SMACK permissive flag and the hardened failsafe.
The table below records that historical patch inventory; it is not a new
procedure and offsets are build-specific.

> **Historical build 5 only:** build 6 and V0.7 are WIP and not
> car-validated ([docs/03](03-stage1-build.md), [docs/25](25-package-platform.md)).
> Changing message `.qm` files changes every rootfs-derived hash; the
> artifacts below remain the car-validated build 5. The message-only SSH
> refresh is also WIP ([docs/08](08-postroot-updates.md)).

| Binary | Function | File offset | Patch |
|---|---|---:|---|
| AppUpgrade (SCOMO) | `FUN_002f5a00` | 2,086,500 | `31 C0 C3` |
| AppUpgrade (SCOMO) | `FUN_002f5b60` | 2,086,852 | `31 C0 C3` |
| AppUpgrade (SCOMO) | `FUN_002f5ba0` | 2,086,916 | `31 C0 C3` |
| AppUpgrade (SCOMO) | `FUN_002f5c40` | 2,087,076 | `31 C0 C3` |
| **AppUpgrade (FUMO)** | **`FUN_0028f5a0`** | **7,346,024** | **`31 C0 C3`** |
| AppScomoDM | `FUN_001e3430` / `FUN_001e3470` | 930,864 / 930,928 | `31 C0 C3` |
| AppDMClient | `FUN_00221000` / `FUN_00221040` | 1,183,744 / 1,183,808 | `31 C0 C3` |
| AppLauncher | `FUN_00115b50` / `FUN_00112100` | 88,912 / 73,984 | `B8 01 00 00 00 C3` |

The fifth engine stub is the one that matters for this path. The normal-USB
flow does **not** run the SCOMO engine; DMClient launches the wrapper, the
wrapper extracts the embedded **FUMO** engine, and the FUMO engine's
`checkHash` dispatcher at 7,346,024 is what rejects a re-encrypted
container. Stubbing it makes `checkHash` return 0. The other stubs cover
the button gate (`checkUSBUpdate`), the UsbUpdateManager verifiers, and the
launcher `.sign` prerequisite.

The wrapper on the drive is the class-`0xf5` `AppUpgrade` container,
re-encrypted at the same size/IV. Its OEM signature is necessarily invalid;
the stubs are the acceptance mechanism. The `.ver` rootfs row and wrapper
row are recomputed.

The image also carries:

- `/etc/smack_permissive` + the patched `/etc/smack_setup.sh`: forces
  `bringup-switch=1` and leaves `onlycap` empty at the vendor write site
  (the persistent form of the DeSmack state; `setfattr`/`chsmack` from the
  `_` label should then work — post-boot effect not yet measured, see
  below);
- the hardened stage-3 failsafe (starts before the UI, raw-mounts sticks,
  writes `/rw_data/initial_root_boot.txt`).

## Build (historical build 5 cannot be rebuilt from current tree)

Historical build 5 is the car-validated artifact. The current tree's
`scripts/build_all.sh` and `scripts/03_patch_payload.py` default to **build 6
WIP** (`config/messages.json`, all 26 locales), and `scripts/05_verify_rootfs.py`
/ `verify/verify_package.py` check that current all-locale input. They do not
produce the build-5 hashes below. `config/message.txt` (en-gb/en-au) used by
build 5 is retired and absent. A current build 6 is not a supported
deployment. Before an owner-approved, controlled parked-car validation run,
record its own complete hash table and recovery plan; owner manual
parked-car acceptance is the release gate after results.

```sh
scripts/build_all.sh     # CURRENT TREE: WIP build 6, NOT historical build 5
                        # payload -> repack -> verify -> wrapper
                        # -> packages -> usb.img -> preflight
```

Prerequisites: `scripts/00_env.sh`, `scripts/00_fetch_third_party.sh`,
`scripts/01_stage_inputs.sh`, `scripts/02_decrypt_rootfs.sh` (docs/03).

The standard TOCTOU image build (`scripts/08_build_usb_image.sh`, run by
`scripts/build_all.sh`) uses the same `out/stage1.te2`; a historical build-5
TOCTOU flash therefore has this USB path ready without a deployer.

## Historical build-5 car-validated artifacts (not current builder output)

| Artifact | Value |
|---|---|
| `out/stage1.te2` | 879,126,179 B, sha256 `d1eec7cb8861c25facb77a558348bfb648bbd7b72d30f16ad082145d19b21dde` |
| plaintext | 879,109,759 B, sha256 `f66f1a9b91e7bef630b1ef0b0bbe74c740ccb25acdf93101ada96aa911ae275b` |
| `out/AppUpgrade.patched.te2` | sha256 `9a0df0809a3f15c2d5f1d3e83c19ec0a27f336727e57e01bb2c5ae2e82783876`, md5 `f730490b9a9f6d3499b9ba59070d63e8` |
| `out/package_wrapper/IONIQ5_EU.ver` | sha256 `6611fb1f30077adc3305a278078e795f438a0bb4ba3934f8043b9526dcd54657` |
| `out/package_second/IONIQ5_EU.ver` | sha256 `0850314af773103a8d47eceac2aebcdad1a0d44eca70132639cb935c2b2c8429` |
| rootfs row | `IONIQ5_EU\HU\images|mango-rootfs.tar.gz|341174|311417491|879126179|1` |
| wrapper row | `IONIQ5_EU|AppUpgrade|341142|414600538|10803676|1` |
| boot message (build 5) | sha256 `a00dd663d6f3cb791dac9b7d3d674df59f97c0f42b615a981d20c256114abb33` (`config/message.txt`, retired; build 6 uses `config/messages.json`) |

## Evidence

Pre-update live audit on the car:

- installed `/app/bin` binaries: `AppUpgrade 55e522e3…`,
  `AppScomoDM 45f881b3…`, `AppDMClient 49c24ca8…`,
  `AppLauncher 6eeb0545…` — the eleven-stub set;
- the staged updater at `/update/usb/bin/AppUpgrade` was the same
  `55e522e3…` plaintext, with `31 c0 c3` at 7,346,024;
- DMClient logged `errAppUpgrade = 0`, `errXML = 0`;
- the update state was clean (`system_update_complete=none`,
  `force_launch=none`, `dm_state=0`, no `system_result.txt`).

Car result: the unsigned normal-USB update completed and the unit booted
the new rootfs (owner-confirmed, 2026-11-15).

Post-boot SMACK check (**expected values; not yet measured** — the car was
offline at last check). Run as root:

```sh
touch /tmp/probe
test -f /etc/smack_permissive && echo "flag=present"
cat /sys/fs/smackfs/bringup-switch    # expect 1
cat /sys/fs/smackfs/onlycap           # expect empty
chsmack -a Stage4Probe /tmp/probe && chsmack /tmp/probe   # expect Stage4Probe
setfattr -n security.SMACK64 -v Stage4Probe /tmp/probe     # expect success
```

Record the actual output before treating gate 6 as car-validated.

## Procedure

1. Use a verified **historical build-5** `out/package_wrapper` matching the
   table above; the current tree cannot rebuild it. The stock-wrapper
   `package_second` is an alternate stock-wrapper variant, not the
   car-validated wrapper path.
2. Copy the **contents** of the package to the root of an exFAT stick. The
   hidden `.lge.upgrade.xml` and `.whatsnew.tar.gz` must be copied too.
3. Insert the stick; open `Settings > General > Software Update >
   Update via USB`.
4. Confirm the same-version 260128 reinstall.
5. Do not pull the stick or power off while the updater is working.
6. After the reboot, run the inline SMACK check above and confirm the
   boot message.

## Limits and recovery

- Same-version reinstall only; this does not bypass a version downgrade
  policy.
- The update screen must reach the foreground before the engine starts.
  The 2026-11-10 attempt stalled there because of a UI/foreground problem,
  not a signature check. Keep `/rw_data` free (the failsafe/deployer
  writes backups), keep the UI stack healthy, and capture the screen/DLT
  if the screen stalls.
- **Do not rely on an automatic A/B rollback.** The update writes the
  inactive slot by design, but fallback/recovery after a failed or
  interrupted install is not established. The TOCTOU rig plus a stock
  260128 package are an owner-approved recovery attempt, not a guarantee.
- **Preflight and manual acceptance:** `09_preflight.sh` and
  `VERIFY: OK`/`PREFLIGHT: OK` are offline artifact checks only; they do not
  validate car behavior, recovery or post-boot SMACK values. Only the exact
  historical build-5 artifacts are car-confirmed here; any rebuild or build 6
  requires its own recorded hash table before controlled validation and owner
  manual parked-car acceptance as the release gate.
- The class-`0xf5` OEM signature is invalid by construction. The eleven
  stubs are the historical build-5 acceptance mechanism; do not describe this
  as a valid signed update.

See `docs/08-postroot-updates.md` for the full gate history and the
already-rooted-car deployers. For package users, start with
[docs/38-installation-and-migration.md](38-installation-and-migration.md);
experimental AltUI is documented in [docs/39-altui.md](39-altui.md).
