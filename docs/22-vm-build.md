# 22 — Building the two VM profiles

TARGET: Ioniq 5 Gen5W_L (Linux), firmware `NE_E.EUR.S5W_L.001.001.260128`
(EU). Status: **WIP; the fidelity GPT image was built and booted locally on
2026-11-26 through `esinit` to systemd Multi-User. Evidence is local-only (the
serial log contains firmware output). Authentic Weston/AppHomeScreen remains
WIP.**

SCOURGE builds two local VM workspaces from the owner's own decrypted rootfs:

- **fidelity** — the vendor kernel and an eMMC-like GPT projection with the
  vendor `esinit`/systemd boot path. This is the closest available boot/policy
  environment, not stock hardware equivalence.
- **usable** — a flat rootfs for the compat kernel (Mode C). It is the fast,
  graphical/package workbench; it is not policy evidence.

No firmware, OEM binaries or assets are committed. Inputs are staged under
`input/`/`work/` and outputs under `work/vm/`, all gitignored.

**Boundary:** this builds local VM workspaces from your decrypted rootfs; it
does not build or validate stage-1 firmware. VM evidence is never car
validation, recovery proof or manual acceptance; see [AGENTS.md](../AGENTS.md)
and [docs/03](03-stage1-build.md) for canonical status/gates.

## Prerequisites

```sh
bash scripts/00_fetch_third_party.sh
bash scripts/00_env.sh
bash scripts/01_stage_inputs.sh
bash scripts/02_decrypt_rootfs.sh
```

You need the owner's validated package and a local decrypted rootfs tree.
`02_decrypt_rootfs.sh` produces `work/stock-plain.tar.gz`, not an extracted
tree; extract it before building:

```sh
mkdir -p work/rootfs
tar -xzf work/stock-plain.tar.gz -C work/rootfs
```

Build tools: `qemu-system-x86_64`, `/dev/kvm` (or TCG), `parted`, `mkfs.ext4`,
`debugfs`, `fakeroot`, `losetup`, `truncate`, `sha256sum`, `tar`. The partition
loop setup may require root/sudo; use a disposable local workspace and do not
point outputs at shared backing images.

The helper wrappers are bash scripts. Run them with `bash`, not `sh`.

## VM inputs

Nothing OEM is committed. The inputs are split by source and profile:

| Input | Source | Fidelity | Usable | External UI |
|---|---|---|---|---|
| `work/rootfs` tree | `02_decrypt_rootfs.sh` → `work/stock-plain.tar.gz`, then extract | required | required | local `prepare_firmware.sh` uses the car rootfs capture; adapt it for a tree |
| vendor `bzImage-4.1.27-abl` | the same decrypted rootfs tree | required | copied for reference; compat uses its own kernel | not used (mainline 6.1) |
| `navi`/`new_gui` | official package or car capture | optional (not exercised in the recorded fidelity run) | optional UI assets | required for themed UI |
| `AppHomeScreen` QML + `images/hmc` | current car pull (`docs/23`) | not used | optional assets | recommended for current UI |
| `micom-dbus-sim` | `tools/vm/build_guest_tools.sh` | optional (`--micom-standin`) | not used | external MCU emulator instead |
| compat kernel + initramfs | `tools/vm/compat/pin-kernel.sh` + `build-initramfs.sh` | not used | required | not used |
| tools image | `tools/vm/build_tools.sh` (helpers) → `scripts/build_tools_image.sh` (manifest + ext4) | scenarios that need tools | not used | not used |
| `/navi2/Data` maps (car; `/navi/Data` in the external VM) | car capture | no | no | optional; only for a non-black Navigation frame |

The external VM's exact inputs and local paths are in [docs/24](24-reference-vm.md).

## Fidelity build

```sh
bash scripts/22_build_vm.sh fidelity \
  --rootfs-tree work/rootfs \
  --output-dir work/vm/fidelity \
  --layout captured \
  --rw-data work/rootfs/rw_data \
  --navi work/rootfs/navi \
  --fill-inactive \
  --weston-wrapper \
  --micom-standin
```

`--micom-standin` needs a prebuilt `tools/vm/guest/micom-dbus-sim`; build it
with `sh tools/vm/build_guest_tools.sh`. That build needs static libdbus
development files (`DBUS_DEV_ROOT`, see `tools/vm/build_research_tools.sh`); if
you do not have them, skip `--micom-standin` or pass `--micom-helper <path>`.
`--weston-wrapper` installs a wrapper but does not install the software-GL
runtime; full Weston/AppHomeScreen rendering remains WIP.

Outputs:

```text
work/vm/fidelity/rootfs.img     sparse GPT image, active root p5
work/vm/fidelity/bzImage        vendor 4.1.27-abl kernel
work/vm/fidelity/profile.json   boot facts and substitutions
work/vm/fidelity/manifest.json  hashes and sizes
```

Layout choices:

- `captured` uses the owner's observed EU partition sizes (`p5` active root,
  `p8` log, `p9` update, `p11` rw_data, `p14`/`p15` navi). Use this for the
  closest boot-path fidelity. `p4`/`p16` are unknown placeholders.
- `projection` uses the smaller public projection for a lightweight lab image.
- `--layout-json` accepts a validated layout file if you derive it from a car
  capture.

Boot facts:

- `root=/dev/mmcblk0p5`; `init=/lib/systemd/esinit`; `p1..p17` GPT.
- MICOM SPI gate is held by `/init-esinit-spi.sh`; `lge_usb_adapter` is
  neutralised by a projection-only modprobe rule.
- `--weston-wrapper` preserves the vendor binary and installs a wrapper that
  only supplies software-GL paths when that runtime exists. It does not build
  or install Mesa/EGL; app rendering remains WIP.
- `--micom-standin` installs `/micom-dbus-sim` and a projection-only service;
  it is a lab substitute for the SPI MICOM handshake.
- These are substitutions, not stock hardware. The exact vendor kernel is
  headless; a rebuilt kernel with `bochs-drm` is a documented fidelity delta.

Check a recorded run:

```sh
python3 -B tools/vm/launch.py run --profile conformance \
  --scenario vendor-esinit-spi \
  --rootfs work/vm/fidelity/rootfs.img \
  --root-partition /dev/mmcblk0p5 \
  --kernel-image work/vm/fidelity/bzImage --timeout 300
python3 -B tools/vm/fidelity/check-stock-boot.py \
  tools/vm/runs/<run-id> --level systemd
```

`vendor-esinit-spi` runs the built `/init-esinit-spi.sh`, which holds the SPI
parameter and execs the real esinit. At `--level systemd` the checker expects the
`p5` root, `Local File Systems` and `Multi-User System` in the serial evidence.
It does **not** claim a full Weston/HMI boot. Use `vendor-esinit-fixture` for
another Multi-User fixture; AppHomeScreen/Weston evidence is still WIP.

## Usable build

```sh
bash scripts/22_build_vm.sh usable \
  --rootfs-tree work/rootfs \
  --output-dir work/vm/usable \
  --assets car-assets/ui
```

This builds a flat 4 GB ext4 with the research `/init` via
`tools/vm/build_rootfs.sh`. The `bzImage` it copies is the vendor kernel for
reference; the compat boot uses the separate pinned kernel. Boot it with
`--kernel compat` and the built rootfs:

```sh
python3 -B tools/vm/launch.py run --kernel compat \
  --rootfs work/vm/usable/rootfs.img \
  --profile research --scenario ui-smoke --qmp-screenshot
```

Car-extracted UI assets are installed through the [car-assets lane](23-car-assets.md);
they are not copied into git.

## Tools and compat prerequisites

```sh
sh tools/vm/build_tools.sh tools.$(date +%Y%m%d).img
sh tools/vm/compat/pin-kernel.sh
sh tools/vm/compat/build-initramfs.sh
python3 -B tools/vm/launch.py doctor --graphics
```

Stale tools images are refused. `scripts/build_tools_image.sh` is the shared
producer: it hashes the tools tree into `manifest.json`, assembles the ext4 with
`mke2fs -d` under `fakeroot` (no loop device, no root, no sudo) and refuses the
image unless `python3 -m harness.tools check --image <img>` passes. It needs
`fakeroot`, `mke2fs`/`debugfs` (e2fsprogs), `truncate` and `python3`; run it as
root only if fakeroot is unavailable. Compat kernel/initramfs bytes are pinned
and gitignored.

## Local validation recorded

On 2026-11-26, a fidelity image built from the owner's own decrypted rootfs
booted the vendor `4.1.27-abl` kernel with `root=/dev/mmcblk0p5` and
`init=/init-esinit-spi.sh`, reached `Local File Systems` and `Multi-User System`
through the real `esinit`, and passed `check-stock-boot.py --level systemd`.
Two non-emulated services failed in that boot: the CarPlay iAP2 service (no
Apple authentication hardware) and `check-mount.service` (the vendor
`/bin/check-mount.sh` is not executable in the extracted rootfs, status
203/EXEC). Neither blocks the target. The serial log and `result.json` contain
firmware output and stay local-only.

The same build also produced the helper-injected `p5`, the MICOM service and the
Weston wrapper. Weston/AppHomeScreen rendering was not part of this run; use the
external stock-init VM in [docs/24](24-reference-vm.md) for authentic UI
evidence.

## Status and limits

- `locally VM-validated`: the GPT build and `esinit` → systemd Multi-User were
  exercised on 2026-11-26; the serial/result evidence is local-only.
- `WIP`: authentic AppHomeScreen rendering, car-snapshot fidelity, maps/audio.
- Do not claim stock equivalence from the projection. MICOM, GPU/EGL, credential
  state and exact partition roles remain limited.
- Never commit build outputs, OEM bytes, keys or personal data.

## Troubleshooting

- `parted`/`mkfs.ext4` failure: check `sgdisk`/`parted` availability and free disk.
- `debugfs` helper injection: paths with spaces are rejected; keep inputs under
  space-free local paths.
- `esinit` stops before systemd: confirm `p8`–`p12` exist and the SPI wrapper ran.
- `weston`/AppHomeScreen missing: install the software-GL path and ensure
  `LIBGL_DRIVERS_PATH` reaches the child; the vendor launcher strips `LIBGL_*`.
- Stale tools image: rebuild with `build_tools.sh` (or re-run
  `scripts/build_tools_image.sh <img> --root tools/vm/toolsroot`); do not bypass
  the manifest.
