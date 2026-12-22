> **Status and release stop conditions — read first.**
> The only car-validated firmware is the **historical stage-1 build 5**.
> **Build 6 is WIP**: the current tree's builder and verifiers default to the
> all-language boot-message path (`config/messages.json`, all 26 locales),
> have no build-6 known-good hash table, and have not run on a car.
>
> **Builder/verifier mismatch (stop before deploying as supported):** current
> `scripts/03_patch_payload.py`, `scripts/build_all.sh`,
> `scripts/05_verify_rootfs.py` and `verify/verify_package.py` use
> `config/messages.json`. They cannot reproduce historical build 5, whose
> retired `config/message.txt` (en-gb/en-au only) is not in this tree. A
> current build will not match the build-5 table below and must not be
> flashed as supported.
>
> **Stop on any hash/ELF/pin/gate mismatch — except the verified package-map
> variant whose header identity and consumed rows verify, which is a warning,
> not a stop (AGENTS rule 4; docs/02, docs/09, docs/11). Do not use the
> build-5 table to bless build 6.** `VERIFY: OK` and `PREFLIGHT: OK` are
> offline checks only; they do not validate the car or recovery and do not
> replace the owner's manual parked-car acceptance. **TOCTOU V0.7 is
> experimental; it booted in the VM lab but is not car-validated** (see
> `docs/25` and `config/v0.7.lock`).

# 03 — Stage-1 firmware build (agent runbook)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

The stage-1 firmware is the modified rootfs delivered by the TOCTOU rig
(docs/01, docs/04, docs/05). Historical build 5 and WIP build 6 carry:

1. The **boot message** patched into every AppStandbyClock
   safety-disclaimer translation. Build 5 used `config/message.txt` and only
   `en-gb`/`en-au`; build 6 uses `config/messages.json` and all 26 firmware
   locales, length-preserving inside each stock `.qm` slot.
2. The **hardened run_stuff failsafe**:
   `/etc/initial_root/{run_stuff_loader.sh, updater_guard.sh}` +
   `initial-root-failsafe.service` (docs/06). The service is ordered
   `After=local-fs.target` and `Before=multi-user.target
   ApplicationLauncher.service`; the loader modprobes the USB stack,
   raw-mounts sticks, writes the boot marker and runs `/bin/sh` payloads.
3. The **eleven updater/launcher stubs baked in** (build 5, four binaries —
   docs/08):
   - **five** validator entry points in `/app/bin/AppUpgrade`
     (`31 C0 C3`): the four SCOMO entries plus the FUMO
     `FUN_0028f5a0` @ 7,346,024 — the engine the normal-USB flow runs;
   - two UsbUpdateManager entries in `/app/bin/AppScomoDM` (`31 C0 C3`);
   - two button-gate entries in `/app/bin/AppDMClient` (`31 C0 C3`);
   - two `.sign`-gate entries in `/app/bin/AppLauncher`
     (`B8 01 00 00 00 C3` — true-on-success; prerequisite for a modified
     AppDMClient to survive a boot).

   The boot-time guard re-applies all eleven (idempotent, size-gated; the
   boot-running binaries are patched with an atomic rename).
4. The **SMACK permissive flag**: `/etc/smack_permissive` plus the patched
   `/etc/smack_setup.sh`. When the flag is present, the script forces
   `bringup-switch=1` and leaves `onlycap` empty at the vendor write site,
   so `CAP_MAC_ADMIN` is not restricted to the `Privileged` label.

## Prerequisites

```sh
scripts/00_env.sh                    # venv: pycryptodome, deflate, cryptography (PyQt5 optional)
scripts/00_fetch_third_party.sh      # pinned TOCTOU repo + TE2 key + nudl
scripts/01_stage_inputs.sh --download   # or --from-dir / --from-zip
                                     # add --minimal for payload-only builds
```

`01_stage_inputs.sh` copies the four inputs, then runs
`01b_audit_inputs.py`, which verifies the `.ver` header identity and the
consumed rows' CRC32/size against the staged files and the pins. A row/ELF mismatch
aborts; an official server repack whose rows all verify (the `.ver`
package-id counter changed) is a warning, not a stop. Never proceed with a
different firmware (docs/09).

`--minimal` stages only the four inputs (about 890 MB) and leaves the full
24 GB tree where it is; export `STOCK_PACKAGE=<tree>` for the package/image
builds (`06_build_package.sh`, `08_build_usb_image.sh`).

## Build (current tree: WIP build 6, not historical build 5)

The commands below run the current WIP build-6 path. `03_patch_payload.py`
uses `config/messages.json` and patches all firmware locales; `05_verify_rootfs.py`
checks that same input. They do not reconstruct historical build 5. Run
offline as WIP; once its own artifact hashes/table and recovery plan are
recorded, an owner-approved, parked, controlled validation run is allowed and
remains WIP. Do not present it as a supported install.

```sh
scripts/02_decrypt_rootfs.sh          # -> work/stock-plain.tar.gz (879,109,759 B)
source scripts/lib.sh                 # selects $PYTHON and the local paths
"$PYTHON" scripts/03_patch_payload.py # -> work/payload/{AppUpgrade,AppScomoDM,AppDMClient,AppLauncher}.patched + all-locale .qm
scripts/04_repack_rootfs.sh           # -> 03b SMACK patch + surgery + failsafe + flag -> out/stage1.te2
load_te2_key
"$PYTHON" scripts/05_verify_rootfs.py
```

Or everything at once (requires the full stock tree for the image):

```sh
scripts/build_all.sh                  # payload -> repack -> verify -> wrapper
                                     # -> packages -> 27 GB usb.img -> preflight
```

`04_repack_rootfs.sh` calls `scripts/03b_patch_smack.py` to regenerate the
patched `/etc/smack_setup.sh` and `/etc/smack_permissive` from the stock
tar. It replaces `/etc/smack_setup.sh` via `surgery.py`, appends the four
failsafe entries plus the flag, and fixes the appended entries' mtimes so
the TE2 hash is deterministic.

## Historical build-5 known-good table (not current builder output)

The chain (in-place tar surgery → fixed-order append with fixed mtimes →
libdeflate L10 → exact-size padding → TE2-encrypt with the stock envelope
as metadata template) is deterministic, but the current tree's inputs differ
from historical build 5. **For historical build 5, compare every artifact
against this table; any mismatch means stop and investigate. Do not expect a
current-tree build to match it.**

> **Build 6 (all-language boot message) is WIP and has no known-good table.**
> Current inputs use `config/messages.json` for all 26 locales; the retired
> build-5 `config/message.txt` (en-gb/en-au only) is not present. The message
> refresh changes every patched `.qm` file and therefore every rootfs-derived
> hash below. Re-record a complete table from a full build and complete owner
> manual parked-car acceptance before calling build 6 known-good or releasing
> it. The `.qm`-only SSH refresh (`tools/deploy_boot_messages.sh`) does not use
> this table and is itself WIP.

| Artifact | Property | Historical build-5 known-good value |
|---|---|---|
| `out/stage1.te2` | size / sha256 | 879,126,179 / `d1eec7cb8861c25facb77a558348bfb648bbd7b72d30f16ad082145d19b21dde` |
| `work/stage1.padded.tar.gz` | sha256 | `f66f1a9b91e7bef630b1ef0b0bbe74c740ccb25acdf93101ada96aa911ae275b` |
| `work/payload/AppUpgrade.patched` | sha256 | `9dda8c03077ff59043d412dd4c351b197247788b97c9a66056792d9c0d3eebf0` |
| `work/payload/AppScomoDM.patched` | sha256 | `b2467b2b7cdf18b4e470b36083867411cae3b9d047739959141b333e5fa1e596` |
| `work/payload/AppDMClient.patched` | sha256 | `e59259a16d3025d07a9f790a07e5eb4837df5cf69b05fcb2b3a64b281221fba5` |
| `work/payload/AppLauncher.patched` | sha256 | `d00efd1363dcaef2c3c5b3c5aefc01d0eea99dce84d60647ab036ce65113e2e0` |
| `out/AppUpgrade.patched.te2` | sha256 | `9a0df0809a3f15c2d5f1d3e83c19ec0a27f336727e57e01bb2c5ae2e82783876` |
| `out/package_second/IONIQ5_EU.ver` | sha256 | `0850314af773103a8d47eceac2aebcdad1a0d44eca70132639cb935c2b2c8429` |
| `out/package_wrapper/IONIQ5_EU.ver` | sha256 | `6611fb1f30077adc3305a278078e795f438a0bb4ba3934f8043b9526dcd54657` |
| `out/package_second/IONIQ5_EU.ver` (current server repack base) | sha256 | `81423b9dcecc15fdb685ccf52667af79dcad357816f1c4bd85bbc6577bbe1459` |
| `out/package_wrapper/IONIQ5_EU.ver` (current server repack base) | sha256 | `12b691ce800b6b2ff55539e1596ce70db4e0aa8a80b3a049e406faaf78159ecd` |
| `config/message.txt` (build 5, retired) | sha256 | `a00dd663d6f3cb791dac9b7d3d674df59f97c0f42b615a981d20c256114abb33` |
| `out/usb.img` | size / sha256 | 28,894,603,490 / `9b55dafbdfe6b2837e2e77b3e539345aff286b5ad919d11f9ef57a190db558c3` |

The two `.ver` rows labelled **current server repack base** are the same build
with the package map the OEM server serves today (`+|…|101489|1` instead of
the `2026.01.28` USB-tree `+|…|1489|1`). The row values are identical; only
the header package-id (and therefore the file hash/size) differs. Compare
against the matching base — not every mismatch is a bad build.

Build-6 input (WIP): `config/messages.json` sha256
`f9929bf437ba0bdd763e744b3a1ec47cbfd910973431b88272a346ceb4a266f6`.
There is no build-6 artifact hash table yet; do not publish or deploy build-6
output as known-good.

Envelope shape: class `0xe0`, IV `5412d68d2f22bf3d30f3c1ff1e715326`, body
879,109,759 B, tar entries 66,841 (genuine 66,836 + four failsafe entries +
the SMACK flag).

## Verification gates and their limits

`05_verify_rootfs.py` prints `VERIFY: OK` only when all of these hold on the
current tree:

- envelope size == 879,126,179; TE2 metadata integrity valid under the
  basename `mango-rootfs.tar.gz`
- decrypt → exact 879,109,759 B plaintext; `gzip -t`; ≥ 66,836 tar entries
- all four failsafe entries plus `/etc/smack_permissive` present
- the hardened service and loader markers (`After=local-fs.target`,
  `Before=…ApplicationLauncher.service`, USB modprobes, raw scan)
- five `31 c0 c3` stubs in `app/bin/AppUpgrade` (SCOMO four + FUMO); two
  each in `app/bin/AppScomoDM` and `app/bin/AppDMClient`; two
  `b8 01 00 00 00 c3` stubs in `app/bin/AppLauncher` (eleven total)
- the patched `smack_setup.sh` carries the flag logic in both write sites
- **all 26 locales** from `config/messages.json` carry their boot message
  (current build-6 verifier input; historical build 5 would not pass this
  check because only en-gb/en-au were patched)

It prints the container sha256 but **does not compare it with the historical
build-5 pins** in this file or `config/firmware_locks.env`. `VERIFY: OK`
therefore says the current tree has the expected current-tree structure, not
that it is build 5 or car-validated.

`09_preflight.sh` runs `verify/verify_package.py` over both package variants
(stock diff, `.ver` rows 341174/341142, signed XML, class `0xf5` wrapper,
manifests, current all-locale `.qm` expectations). It is fail-closed for the
files it checks: a missing `stage1.te2`, `package_second/`,
`package_wrapper/`, `usb.img` (unless `SCOURGE_SKIP_USB_IMAGE=1`) or
`OUT_DIR/clean.json` stops the run before `PREFLIGHT: OK` and names the missing
path. `SCOURGE_SKIP_USB_IMAGE=1` makes `PREFLIGHT: OK` a payload-only result
without checking the USB image.

`OUT_DIR/clean.json` is the release inventory the build writes after the
packages and the USB image exist: every shipped file with its sha256 and
size. Preflight verifies it against the tree, so a deleted, changed or
extra file under a shipped root fails. This is self-consistency with the
inventory generated by the same build, not an independent attestation.
`21_sbom.py --check` then requires every inventory artifact to be accounted
for in `release/clean.sbom.json` by a component or by an exemption with a
reason; a new shipped artifact needs an SBOM entry.

**Preflight limits:** none of `05_verify_rootfs.py`, `verify_package.py` or
`09_preflight.sh` checks build-5 hash pins, verifies booting on the head unit,
tests recovery/A-B behavior, measures post-boot SMACK state, or grants release
approval. They are offline artifact gates only.

## Manual parked-car acceptance gate

A green build, `VERIFY: OK` and `PREFLIGHT: OK` do not make a build
car-validated. Before a new build/release is called known-good, the owner must
manually accept that exact artifact on their own parked, off-road car and
record:

- the exact artifact hashes and a complete hash table for that build (never
  reuse build-5 hashes for build 6);
- complete offline verification/preflight output and the build inputs;
- install/reboot result, boot message, failsafe execution, updater-stub
  readback and actual post-boot SMACK/onlycap values where applicable;
- the "not tested" list and any accepted warnings; any failure is a stop.

Until that manual gate is complete, the build is **WIP** and must not be
released as supported. Acceptance does not block the controlled validation run
needed to gather that evidence (own hashes/table + recovery plan, explicit
owner approval, parked/off-road, labelled WIP). Historical build-5 acceptance
applies only to its exact recorded artifacts.

## Pitfalls (all hit at least once during development)

- **Wrong basename on inspect:** `integrity_valid: false` almost always
  means you inspected `stage1.te2` instead of a `mango-rootfs.tar.gz`
  symlink (docs/02).
- **Compression ceiling exceeded:** the additions must compress under
  879,109,759 B; the ceiling check aborts with the overrun amount.
- **Trailing gzip bytes:** the genuine stream has 8 trailing bytes; keep
  them.
- **Append order and mtimes:** the four failsafe entries and the SMACK flag
  are appended in the script's order; `04_repack_rootfs.sh` fixes their
  mtimes to absolute epochs so the TE2 hash does not depend on the host
  timezone or checkout time.
- **Do not "fix" the loader's "ten" comments:** `run_stuff_loader.sh` is
  byte-frozen as part of the car-validated payload; editing either comment
  changes the output and breaks the historical build-5 `d1eec7cb…` reference.
  The guard actually re-applies eleven stubs; docs/06 records the discrepancy.
- **Current build hashes differ from the build-5 table:** the current tree
  defaults to build-6 all-locale input. Stop; do not edit pins or the table
  to make the hashes agree. Build 6 needs its own recorded artifact
  hashes/table before controlled validation and manual acceptance before any
  release claim.
- **PyQt5 absent:** the `.qm` runtime check is skipped, not failed — the
  byte-level check still runs.

## What is NOT in this build

- No changes beyond the eleven stubs, the SMACK flag, the boot message, and
  the hardened failsafe: the boot images stay genuine (bootloader RSA
  valid) and the signed `.lge.upgrade.xml` stays stock.
- Build 5 patched only en-gb/en-au; build 6 patches all 26 locales and is WIP.
- The AppDMClient/AppLauncher/FUMO stubs and the normal-USB path are
  car-validated (2026-11-15) only in historical build 5; see docs/08 and
  docs/17. Build 6 and TOCTOU V0.7/Unsigned V0.3 are not car-validated.
