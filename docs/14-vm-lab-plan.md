# Ioniq 5 Gen5W — VM Lab plan (historical)

**Date:** 2026-11-07 · **Workspace:** `~/ioniq/vm` (→ dedicated repo) · **Sync target:** this repository (SCOURGE)

> **Historical plan and dated log — not the current runbook.** Start with
> [docs/14-vm-lab.md](14-vm-lab.md), [docs/37-vm-iteration.md](37-vm-iteration.md),
> [tools/vm/RUNBOOK.md](../tools/vm/RUNBOOK.md) and
> [tools/vm/BUILD.md](../tools/vm/BUILD.md). Names such as `PLAN.md`,
> `NOTES.md`, `FIDELITY.md`, `compat/FIDELITY.md` and `docs/RUNBOOK.md`
> below refer to the external VM repo or early layout, not files in this
> checkout. VM evidence here never establishes car recovery, firmware
> validation or release acceptance.

Prioritized TODO + project plan for the Ioniq 5 Gen5W VM harness. This file is
the master plan; it becomes the VM repo's `PLAN.md` and seeds
`docs/14-vm-lab.md` in SCOURGE (adapted, policy-compliant).

---

## 0. Decisions (recorded 2026-11-07)

1. **Two modes, both first-class and documented:**
   - **Mode V (vendor fidelity):** exact `4.1.27-abl` kernel + decrypted rootfs.
     Ground truth for *policy* testing: SMACK, signature gates, update policy,
     crypto/credential paths, security gotchas.
   - **Mode C (compat):** pinned modern kernel + same decrypted rootfs. For
     graphical UI work: QML, packages, AppHomeScreen, interactive debugging.
2. **Screenshots AND interactivity — screenshots first.** Screenshot capture is
   P0 and the primary artifact for agents; interactive windows (GTK/VNC) come
   after the screenshot path is solid.
3. **"Good enough" compat is fine.** No i915 passthrough, no vendor-kernel DRM
   backport. Fidelity deltas are documented, not solved.
4. **Network/passthrough policy change accepted.** Opt-in user-mode networking
   and USB passthrough are allowed features; default stays air-gapped
   (`-nic none`), conformance profile forbids them.
5. **Compat kernel is the priority.** Risky work (offline `vmlinux` patch,
   gdbstub determinism hardening, vendor-kernel graphics) is demoted to P3.
   The gdbstub boot stays as-is (works today, known-fragile).
6. **Dedicated VM repo + periodic SCOURGE sync.** The VM work gets its own git
   repo; notes, source, docs and findings are periodically cross-committed into
   an appropriate SCOURGE section so others can build & use VMs for testing.
   Cross-commits must respect SCOURGE repo policy (§5 below).

---

## 1. Current state (verified 2026-11-06)

### What works
- KVM boot of the exact vendor kernel + decrypted EU 260128 rootfs (gdbstub
  SDHCI patch, `-smp 1`, serial-only).
- USB mass storage, `texfat`, update-tree discovery, split synthetic storage,
  environment audits.
- D-Bus session/system buses + micom/appmanager/applauncher/automount/credman
  fixtures; real AppLauncher/ApplicationManager/AppDMClient lifecycle
  scenarios; sigstub A/B (research profile).
- Managed research/conformance profiles, 13 scenarios, ~122 unit/VM tests,
  explicit qcow2 overlays, per-run `result.json` (schema 3).
- Mesa 11.2 swrast + LLVM 3.8 bundle: unmodified AppDMClient initializes Qt/EGL
  (headless Weston + no-op IVI compositor).

### Hard constraints found (drive the two-mode design)
- **The vendor kernel cannot produce graphics under QEMU.** Embedded config:
  `# CONFIG_FB is not set`, `# CONFIG_VGA_CONSOLE is not set`,
  `# CONFIG_DRM_FBDEV_EMULATION is not set`, `CONFIG_DRM_I915=y` only; no
  bochs/QXL/virtio-gpu/vmwgfx; no virtio PCI/MMIO; no 9p. QEMU cannot emulate
  i915 and this host is AMD-only → Mode V is headless-only, by design.
- Vendor rootfs ships Weston 1.10 (headless/fbdev/drm/ivi backends, pixman
  renderer), `/usr/libexec/weston-screenshooter` (Wayland client → PNG),
  `wcap-decode`, Qt 5.4.1, systemd + `systemd-udevd`, `esinit`, socat,
  busybox. Mesa bundle adds `swrast`/`kms_swrast`/`virtio_gpu`/`vmwgfx` DRI
  drivers (usable by a compat kernel's stack).
- Host: Arch/omarchy kernel 7.2.15 with `virtio_gpu`, `bochs`, `virtio_input`,
  9p, `virtio_net` modules + `CONFIG_SECURITY_SMACK=y` (Mode C can boot with
  `lsm=smack` for closer policy behavior); QEMU 11.1.2 with GTK/VNC/SPICE/dbus
  displays, virglrenderer present; KVM on a 16-thread AMD-only host.
- Vendor kernel `CONFIG_SMP=y`, `NR_CPUS=4` → `-smp 2/4` is legitimate to try.

### Gaps (non-graphics)
- Tools images are stale vs `toolsroot/` (`tools.dev.img` — the default — has
  the oldest `phase4.sh`); no manifest/version gate.
- No screenshot/QMP/display/input support in `launch.py` (hardcoded
  `-display none -vga none -monitor none`).
- No state reuse (`--keep-overlay` exists, no `--state/--reuse`), no run
  management (`list/show/extract/prune`), ~730 run dirs / 2.7 GB accumulate.
- No file share (9p) or network; every script change needs an image rebuild.
- No failure bundles; no known-issue/expected-fail metadata
  (`update-graphics` FAIL is a diagnosed Qt shutdown hang, not a regression).
- `doctor` doesn't check tools version, QEMU capabilities, or stale processes.
- Helper build only rebuilds 3 of ~8 helpers; others are untracked binaries.
- `probes/`, `toolsroot/`, `guest/` sources are not hashed into
  `harness_sources` provenance.
- No git repo; `vm/` is ahead of `project/vm` with no history.

---

## 2. Target architecture

```
                     ┌────────────────────────────┐
                     │  VM repo (git)             │
                     │  harness/ guest/ probes/   │
                     │  toolsroot/ compat/ docs/  │
                     │  PLAN.md NOTES.md          │
                     └──────────┬─────────────────┘
                                │ sync-to-scourge.sh (curated, policy-checked)
                                ▼
                     ┌────────────────────────────┐
                     │  SCOURGE (AGPL)            │
                     │  docs/14-vm-lab.md         │
                     │  tools/vm/ (selected src)  │
                     │  findings in docs/ui, etc. │
                     └────────────────────────────┘

Mode V (policy ground truth)      Mode C (UI / graphics)
  vendor 4.1.27-abl kernel          pinned compat kernel + initramfs
  decrypted vendor rootfs           same decrypted vendor rootfs
  headless Weston (pixman)          virtio-vga/bochs + Weston fbdev|drm
  serial + gdbstub SDHCI patch      QEMU GTK/VNC window (opt), QMP
  weston-screenshooter PNGs         QMP screendump PNGs (primary)
  no input (by design)              virtio-tablet/kbd + QMP input inject
  policy/crypto/update research     QML/package/AppHomeScreen work
```

**Shared:** same harness (`launch.py` + `harness/`), same scenarios/profiles,
same overlay hygiene, same tools/payload images where possible. Every run
records `mode: vendor|compat` and a fidelity note.

**Division of truth:**
- Security/policy findings (SMACK labels, signature gates, `.sign` checks,
  update policy, credential handling) are only claimed from **Mode V**.
- UI/QML/layout/input findings and screenshots for humans come from
  **Mode C**, labeled "compat kernel, not stock kernel fidelity".
- `docs/ui/*` claims stay sourced from decompilation + car/VM-vendor evidence;
  Mode C screenshots are supporting evidence, not policy proof.

---

## 3. Repo & SCOURGE sync design

### 3.1 VM repo

- **Location:** `git init` in `~/ioniq/vm/` (keeps all paths and
  symlinks working; the ioniq workspace itself stays a non-repo). Repo name:
  `vm-lab` (remote optional).
- **License:** AGPL-3.0-only + SPDX headers on all first-party files from day
  one — makes SCOURGE cross-commits mechanically clean.
- **.gitignore:** `runs/`, `*.img`, `*.qcow2`, `.cache/`, `__pycache__/`,
  `build/`, `graphics-*/packages/`, `payload/` build outputs, `*.log`,
  `vmlinux*`, `bzImage`, `r2.img`, symlinks into the share. Nothing OEM-derived
  is ever committed; images are built from the user's own staged firmware
  (SCOURGE docs/03 flow) or referenced read-only.
- **Layout (mostly existing):** `launch.py`, `harness/`, `profiles/`,
  `scenarios/`, `probes/`, `guest/`, `toolsroot/`, `tests/`, `regress.py`;
  new `compat/` (kernel pins, config, initramfs recipe), `docs/` (runbooks,
  findings), `PLAN.md` (this file, maintained), `NOTES.md` (research log),
  `sync-to-scourge.sh`.
- **Update `ioniq/AGENTS.md` + `vm/DEVELOPMENT.md`** source-of-truth wording:
  the repo replaces the old "reconcile into `project/vm`" step.

### 3.2 SCOURGE sync (periodic, curated)

- **Cadence — standing rule for any agent executing this plan:** when a
  milestone in §6 has its acceptance criteria met, run `sync-to-scourge.sh`
  and land a "VM lab update" commit in SCOURGE **before starting the next
  milestone**. Not per-run, not mid-milestone, never hand-copied (§7 risk
  5). The script is built in P0-1; if it slipped, a milestone-end sync may
  be assembled manually but must still pass every §5 check.
- **Target sections:**
  - `docs/14-vm-lab.md` — public runbook: what the lab is, Mode V vs Mode C,
    what each can/cannot prove, build-from-your-own-firmware instructions
    (hook into existing `scripts/01_stage_inputs.sh` / `02_decrypt_rootfs.sh`),
    how to run scenarios, how to screenshot, how to validate a package in the
    VM before the car.
  - `tools/vm/` — selected, sanitized source (harness, probes, guest helpers)
    with SPDX headers.
  - Findings cross-posted into existing docs where relevant
    (`docs/07-packages.md` validation notes, `docs/ui/`, `docs/11`).
- **sync-to-scourge.sh checks (SCOURGE policy, enforced):**
  1. SPDX header present on every copied first-party file (docs/ exempt).
  2. No OEM-derived bytes: refuse any image, extracted binary, firmware,
     `*.tar.gz`, run artifacts containing vendor content; only source/docs/
     sanitized findings cross.
  3. No secrets/personal data (CIFS paths, hostnames, keys, LAN details).
  4. Status labels attached: `car-validated` / `VM-validated (mode)` / `WIP`.
  5. Fetch-not-vendor: compat kernel + Mesa deps are pinned-by-hash and
     fetched at build time, never committed.
- **This PLAN/TODO** goes in as `docs/14` appendix or `tools/vm/PLAN.md`
  (policy-compliant markdown).

### 3.3 Initial cross-commit (completed 2026-11-07)

Done before new VM work started — SCOURGE commit `da6b72d` ("VM lab:
docs/14 runbook seed + master plan (WIP)", pushed to
`github.com/nickles-lee/hkg_SCOURGE`):

1. Plan copied into the local ioniq workspace for posterity
   (`~/ioniq/vm/PLAN.md`, untracked until P0-1 gitignores it).
2. SCOURGE gained `docs/14-vm-lab.md` (runbook seed) and
   `docs/14-vm-lab-plan.md` (this plan, sanitized: local paths and host
   details genericized, mirror note attached), plus an AGENTS.md routing
   row and a README bullet.
3. No source import yet — `tools/vm/` source sync happens at P1-13 once
   SPDX headers exist in the VM repo.

---

## 4. Prioritized TODO

Effort: **S** ≤ 0.5 d · **M** 1–2 d · **L** 3–5 d · **XL** 1–2 wk

### P0 — Foundation: trustworthy baseline + screenshots + compat spike

| # | Task | Effort | Acceptance |
|---|---|---|---|
| P0-1 | **VM repo setup**: `git init`, `.gitignore`, SPDX headers, `PLAN.md`, `NOTES.md`, README, `sync-to-scourge.sh` (enforces the §5 checks), initial commit | S | Clean clone reproduces a managed scenario; `git status` clean; no OEM bytes in history; sync script self-test refuses an OEM/secret-bearing file |
| P0-2 | **Tools manifest + staleness gate**: `toolsroot/manifest.json` (file→sha256), embed build ID in image, `launch.py` refuses/`doctor` warns on mismatch; `run-phase4.sh` refuses stale tools | S | Stale `tools.dev.img` is detected and reported; rebuild path documented |
| P0-3 | **Rebuild tools from source**: extend `build_research_tools.sh` to compile all helpers (automount, credman, micom, usb-signal, CAN sim), byte-compare vs image | S–M | All helpers rebuilt from `guest/*.c`; one tools image passes all scenarios |
| P0-4 | **Screenshot infra — Mode V**: `weston-screenshooter` probe (headless Weston socket), PNG extracted via tools/payload dump; `vm extract` copies artifacts out of a retained overlay | S–M | phase4/AppUpgrade runs produce `wayland-screenshot.png` in the run dir |
| P0-5 | **Screenshot infra — Mode C / generic**: QMP socket (`-qmp`), `screendump` helper, `--screenshot` flag on `launch.py run`, PNG stored in run dir | S–M | Any run with a display device produces a valid PNG without human interaction |
| P0-6 | **Compat kernel spike** (host kernel first): mkinitcpio initramfs with virtio/9p/virtio-gpu/bochs modules, boot vendor rootfs via virtio-blk, `virtio-vga` + GTK window, Weston fbdev + IVI, `qmlscene` probe rect, QMP screenshot | M–L | Boot < 15 s; `/dev/fb0` or `/dev/dri`; Weston 1.10 up; screenshot shows the probe rect at 1280×720; no gdbstub involved |
| P0-7 | **Deterministic QEMU flags**: `-no-user-config -nodefaults -name … -uuid … -rtc base=utc`, record in `command.json` | S | Identical argv across runs; no host QEMU config leakage |
| P0-8 | **SMP/memory experiments (Mode V)**: `-smp 2/4`, `noapic` on/off, `-m` sizing; measure boot + llvmpipe/Qt times; pick safe defaults | S–M | Matrix documented; default updated if wins are safe; regressions still pass |
| P0-9 | **Failure bundles**: on FAIL/timeout, collect dmesg tail, `ps`, mounts, weston.log, QML logs, serial tail, screenshot (if any) into run dir + summary | M | One command explains most failures without a re-run |
| P0-10 | **Doctor 2.0**: tools version, QEMU version + needed devices, KVM, disk, stale QEMU/overlays, compat-kernel artifacts, capability report (`--graphics`) | M | `doctor` fails fast with actionable output before boot |
| P0-11 | **Known-issue metadata**: scenario `expected_fail`/known-issue fields; `update-graphics` marked known-FAIL (Qt shutdown hang) with probe link | S | Regressions distinguish known issues from new breaks |

### P1 — Two-mode harness + daily workflow

| # | Task | Effort | Acceptance |
|---|---|---|---|
| P1-1 | **Mode C harness support**: `--kernel vendor|compat` (compat = pinned kernel+initramfs+virtio disks, `lsm=smack`, no gdbstub), mode profiles, `result.json` records mode + fidelity notes | M | Both modes run managed scenarios from one CLI; mode visible in every result |
| P1-2 | **Pin the compat kernel**: fetch-not-vendor pin (preferred: pinned 6.12 LTS or pinned Arch kernel version) + config/initramfs recipe + hashes; document fidelity deltas vs 4.1.27 | L | Reproducible from pins on a clean host; `doctor` verifies artifacts |
| P1-3 | **ui-smoke scenario** (Mode C): Weston + IVI + `qmlscene`/AppHomeScreen; assertions = process alive + QML log lines + screenshot artifact | M | PASS from clean invocation; PNG + logs in run dir; works for agents |
| P1-4 | **9p share** (Mode C): `--share DIR`, guest mount helper; host-editable scripts/QML without image rebuilds | M | Edit file on host → visible in guest next command; tools rebuild no longer needed for script iteration |
| P1-5 | **Interactive display**: `--display gtk|vnc[:n]` (default none), `virtio-tablet-pci` + `virtio-keyboard-pci`; document VNC for remote devs | S–M | Dev can click the probe rect in a window; input events observed in guest logs |
| P1-6 | **Input injection**: QMP `input-send-event` wrapper (`vm click x y`, `vm key <qcode>`); multi-touch later | M | Scripted click changes QML state; screenshot confirms; usable by agents |
| P1-7 | **State reuse**: `--state DIR` + `--reuse`/`--reset` (persistent named overlays for rootfs/tools) | M | Install once → reboot with state; `--reset` returns to pristine backing; backing hashes unchanged |
| P1-8 | **Run management**: `--label`, `vm list/show/extract/prune/gc` | M | Runs searchable by label; prune safely reclaims the 2.7 GB backlog |
| P1-9 | **Opt-in networking** (Mode C first): `-netdev user,restrict=on` + hostfwd SSH; default still `-nic none`; conformance forbids | M | Guest reaches a controlled endpoint; policy change documented + audited |
| P1-10 | **WiFi-app UI scenario**: install payload → real AppHomeScreen → patched QML page screenshot + QML-error capture (feeds the wifi validation plan, Phase 4) | M | `WifiPage` visible in PNG or its QML errors captured; findings appended to app docs |
| P1-11 | **Provenance extension**: hash `probes/`, `toolsroot/`, `guest/` sources into `harness_sources` | S | Any probe/script change is visible in `result.json` |
| P1-12 | **Docs consolidation + two-mode runbook** (VM repo): one quickstart per mode, capability matrix, graphics runbook, troubleshooting; supersede stale claims in `VM-HARNESS.md`/`README.local.md` | M | A new dev reaches a screenshot in each mode following only the runbook |
| P1-13 | **First full SCOURGE sync**: `tools/vm/` source import with SPDX headers + updated `docs/14`, run through the P0-1 sync script | M | SCOURGE lint clean; SPDX everywhere; no OEM bytes; status labels present |

### P2 — Comfort, coverage, fidelity

| # | Task | Effort | Acceptance |
|---|---|---|---|
| P2-1 | Visual regression: baseline PNGs + pixel-diff threshold + rebaseline flow | M | UI change produces reviewable diff |
| P2-2 | Persistent VM daemon: `vm start/console/exec/stop/status/screenshot` without cold boots | L | Start once, iterate all day; state survives |
| P2-3 | `wcap` build (Weston 1.10) + recording probe; `wcap-decode` extraction | M | Short vendor-UI recording decodable to frames |
| P2-4 | Virgl: `virtio-vga-gl` + GTK GL; measure vs llvmpipe; keep software fallback | M | Faster UI or documented no-win |
| P2-5 | Audio (Mode C): `intel-hda`/`hda-duplex`; ALSA probe | S–M | Guest sees a card; test tone works |
| P2-6 | USB host passthrough (opt-in): WiFi/BT/CAN dongles to guest | M | Dongle visible in guest; security boundary documented |
| P2-7 | Recovery scenarios (Mode V): reboot, power-loss, corrupt media, no space, USB removal, repeat update | L | Expected abort/retry/cleanup observed, not just survival |
| P2-8 | Vendor systemd/esinit partial boot (Mode V): minimal units, service ordering, D-Bus activation | L | Documented partial stock-boot; no false equivalence claims |
| P2-9 | CAN/micom expansion: broader vehicle-state simulation | L | Deterministic vehicle-state tests beyond current stubs |
| P2-10 | Parallel-run governor: lock/queue heavy boots, cap concurrency | M | Repeated parallel suites don't hit EHCI timeouts |
| P2-11 | Performance: qcow2 cache modes, CPU pinning, boot benchmarks | M | Repeatable numbers; defaults tuned for 16-thread host |
| P2-12 | Milestone-checkpoint SCOURGE syncs (§3.2 standing rule); findings into `docs/ui`, `docs/07`, `docs/11` | S each | Cross-commits pass policy checks each time |

### P3 — Risky / blocked (deliberately deprioritized)

| # | Task | Effort | Verdict |
|---|---|---|---|
| P3-1 | Offline `vmlinux`/PVH boot fix (kill gdbstub dependency) | L | Deprioritized per decision 5; gdbstub works, retry-later |
| P3-2 | gdbstub hardening (bounded retry, stop-reason logging) | M | Only if P3-1 fails to land first |
| P3-3 | QEMU DRM driver backport to vendor 4.1.27 kernel | XL/blocked | Needs vendor kernel source; not planned |
| P3-4 | Intel i915 passthrough | XL/hardware | Host is AMD-only; not planned |
| P3-5 | Custom RDP/VNC/input bridge on vendor headless compositor | L–XL | Only if Mode C is ever unacceptable |
| P3-6 | Real GPU/radio/CAN-timing fidelity | out of scope | Traces + car tests only |

### P0.5 — Stock AppHomeScreen bring-up (2026-11-24, WIP research)

This slice proves the stock app can run and render its home-screen QML in
Mode C, but it is **not** stock UX fidelity. The capture uses placeholder
theme assets and a research layer helper; input delivery works, but the
app-manager service (FG handshake) is unresolved.

| # | Task | Effort | Acceptance / blocker |
|---|---|---|---|
| S1 | CAN startup fix: vcan `can0` before `AppHomeScreen` | S | No `__fdelt_chk` abort; app stays alive (done) |
| S2 | GL compositor + IVI surface; avoid the pixman 0×0 assertion | S | Weston GL + Mesa `kms_swrast`; surface created (done) |
| S3 | Research `ivi_controller` layer helper | M | Surface in WM layer 107/4000; frame visible (done, lab-only) |
| S4 | Theme placeholder staging + provenance label | S | 32 missing PNGs staged locally; captures labelled placeholder (done) |
| S5 | Launcher boot info + persistence admin | M | argv sets `LCD/ECO/GUI_VARIANT` and day-night; `pers_admin_svc` runs on a guest system bus and `PersistentManager` reads/writes settings (done). A PCL write of ASCII `"0"` makes the app read `APP_HOME_SCREEN_TYPE=0`, but it still normalizes to `1`; `LANGUAGE` and full boot info still need the shm |
| S6 | FG/input focus | M | `ivi-input-controller.so` loads via `ivi-input-module`; `probes/ivi-focus.c` sets acceptance/focus and defaults to surface `11000` (optional arg). Run `1795540970918967510` reports `INPUT 11000`. QMP clicks do reach the app (`WAYLAND_DEBUG` `wl_pointer.enter`/`button` on `wl_surface@16`; QML `PREVIEW_PRESSED` in run `1795552428638202836`). The press landed at `0,0` because Qt's `pointer_enter` ignores the enter coordinates and uses the stored motion position; a lab-only `libwlptr.so` listener shim fixes the press, after which the all-menus click fires `MENU_ITEM_CLICKED id=18` and `AppHomeEngine::request(evetid=304, appid=121, reason=40)` in run `1795552582830614177`. The screen still does not change because `com.lge.hyundai.avn.appmanager` is not running (`ServiceUnknown`); the app-manager service is the remaining blocker. `AppLauncher 0/2` with `wayland-egl` timed out; launcher-child QtQml crash unresolved. WIP |
| S7 | Menu-grid DB/SMACK + all-menus screen | M | `MenuHome`/`CustomLayoutDB` created; a qml_new2.0 preview overlay renders the menu grid (done, lab-only). The `KEY_EVT_REQUEST_GOTO_SCREEN_ALL_MENUS` event loads the stock `Screen_HomeScreen_AllMenus.qml` and captures a full 1920×720 frame with placeholders (done, lab-triggered). The real boot path remains WIP |
| S8 | Launcher-child QtQml crash | M | Child reaches its surface; no restart in `libQt5Qml` |
| S9 | Car-side theme PNGs / `new_gui` materialisation | M | Real wallpapers/icons; file GitHub issue at push |
| S10 | Stock UI WIP probe/scenario | M | Explicit placeholder/lab-intervention metadata; never stock-equivalent |

---

## 5. SCOURGE cross-commit policy checklist (enforced by sync script)

- [ ] File is first-party and carries `SPDX-FileCopyrightText: 2026 The SCOURGE
      Project contributors` + `SPDX-License-Identifier: AGPL-3.0-only`
      (after shebang; C form for C sources; docs/ exempt).
- [ ] No firmware images, OEM binaries, OEM-derived artifacts, `*.tar.gz`,
      run logs with vendor content, or anything from `input/ work/ out/ runs/`.
- [ ] No TE2 key material, credentials, pubkeys, LAN/host details.
- [ ] Third-party material (compat kernel, Mesa) referenced by pinned URL+hash,
      fetched at build time — never committed.
- [ ] Every claim labeled: `car-validated` / `VM-validated (vendor kernel)` /
      `VM-validated (compat kernel)` / `offline-validated` / `WIP`.
- [ ] Information minimization: no unused-vulnerability writeups; platform
      gates documented, not weaponized.
- [ ] Target header (`TARGET: Ioniq 5 Gen5W_L, 260128 (EU)`) on firmware-specific
      scripts; scripts runnable via `sh`/`python3` (no +x dependence).

---

## 6. Milestones

- **M1 (week 1):** P0-1..P0-5, P0-7..P0-11 — repo live, tools trustworthy,
  screenshots working in both modes, failure bundles, doctor 2.0.
  - **SCOURGE sync checkpoint:** refresh `docs/14` status + carry M1
    findings across (§3.2 standing rule).
- **M2 (week 2):** P0-6 + P1-1..P1-3 — compat spike → `--kernel compat` +
  pinned kernel + `ui-smoke` PASS with screenshot.
  - **SCOURGE sync checkpoint:** compat-mode + `ui-smoke` evidence into
    `docs/14`.
- **M3 (week 3):** P1-4..P1-12 — 9p share, interactivity (window + input),
  state reuse, run mgmt, WiFi-app UI scenario, docs; **ends with the first
  full SCOURGE sync (P1-13)**.
- **M4 (weeks 4+):** P2 items in order; P3 only as capacity allows.
  - **SCOURGE sync checkpoint:** after each completed P2 batch (P2-12).

**Rough totals:** screenshots-everywhere ~1 wk; two-mode harness + pinned
compat ~1.5–2 wk; daily workflow + interactivity + sync ~1–1.5 wk; comfort
items beyond that.

---

## 7. Risks / open questions

1. **Vendor Weston on compat kernel** (udev/systemd age vs 7.x kernel) is the
   main M2 unknown — spike answers it early; fallbacks: manual `/dev` setup,
   `init=/init`, or older pinned kernel (6.1/5.15).
2. **Compat kernel pinning source** (Arch rolling vs kernel.org LTS build) —
   decide after spike; requirements: virtio-gpu/bochs/9p/virtio-input/SMACK.
3. **Mode C SMACK** (`lsm=smack`) approximates but does not reproduce 4.1.27
   policy semantics — policy claims stay Mode-V-only.
4. **EHCI concurrency flakiness** observed once — the governor (P2-10) is the
   fix; one-shot runs, the daemon and regression suites now share the lock.
5. **SCOURGE sync discipline** — the sync script must be used, not hand-copied;
   it enforces headers and byte rules so nothing OEM leaks.

## 8. Explicitly not planned

- Making the vendor kernel display graphics (blocked by kernel config).
- Intel GPU passthrough on this host.
- Treating `update-graphics` FAIL as a display problem (it's the known
  QtWayland shutdown hang).
- Solving `verifyKeyFile`/credential provisioning (unchanged, Mode V research).

---

## 9. Progress log

- **2026-11-07 — P0-1 complete** (`9f2c71f`): `vm-lab` repo initialized with
  `.gitignore`, SPDX headers (59 code files), `LICENSE`, `PLAN.md`,
  `NOTES.md`, README/dev-doc source-of-truth updates, local `docs/14-vm-lab.md`,
  and `sync-to-scourge.sh` with a passing refusal-rule self-test. 100 files /
  506 KB committed; no images or OEM bytes. Clean clone + managed `boot`
  scenario → `HARNESS_CHECK boot PASS`, `PASS rc=0`.
- **2026-11-07 — P0-2 complete**: deterministic `toolsroot/manifest.json`
  embedded in the image; `harness/tools.py` compares it via read-only
  `debugfs`. `build_tools.sh` writes and self-checks the manifest and sizes
  the image from the tree. `launch.py` refuses stale tools for managed
  scenarios, `doctor` reports `tools_manifest`, and `run-phase4.sh` refuses
  with rebuild instructions. Legacy `tools.dev.img` detected as
  `unmanifested`; rebuilt `tools.p0-2.img` is `fresh` and
  `usb-discovery` PASSes. 126 unit tests OK.
- **2026-11-07 — P0-3 complete**: one shared builder compiles all seven
  `guest/*.c` helpers (entropy, applauncher/appmanager/automount/credman,
  micom, usb-signal, tweaks CAN sim) into `build/helpers/`, `toolsroot/`,
  `guest/`, and the tweaks payload. `build_tools.sh` byte-compares the five
  toolsroot helpers against the image; rebuilt helpers are byte-identical
  (manifest build id unchanged). Scenario sweep with `tools.p0-3.img`:
  flat boot/usb-discovery/dbus-ready/dmclient-events/environment-audit PASS,
  updater-launch PASS at `--timeout 600`; split entropy-ready,
  storage-isolation, vendor-lifecycle, vendor-lifecycle-sigstub,
  applauncher-sigstub PASS. Known pre-existing issue for P0-11: flat
  `entropy-ready` fails nonblocking getrandom (legacy image too; split passes).
- **2026-11-07 — P0-4 complete**: raw artifact channel over a second QEMU
  serial port (`/dev/ttyS1` → `artifact-serial.bin`), with `--screenshot` on
  `launch.py`, automatic extraction of `wayland-screenshot.png` into the run
  dir, sha256 in `result.json`, and `run-phase4.sh` requesting a screenshot by
  default. The guest trap disables tty `-opost` to keep PNG bytes intact.
  `phase4.sh` now creates the missing `rw_data/var` target so Weston starts in
  flat runs. Evidence: phase4/AppUpgrade `PASS`, valid 1920×720 PNG; the image
  is black because Mode V Qt is offscreen (content is Mode C's job). 132 unit
  tests pass.
- **2026-11-07 — P0-5 complete**: `harness/qmp.py` QMP client
  (`qmp_capabilities` + `screendump format=png`, PNG validation) and
  `launch.py --qmp-screenshot` with `--display-device none|std|virtio-vga`.
  Capture runs before QEMU is killed, including on failures. Evidence:
  managed boot with `std` and with `virtio-vga` produced valid 720×400 PNGs
  with sha256/dimensions in `result.json`. 136 unit tests pass.
- **2026-11-07 — P0-6 complete**: `compat/mkinitcpio.conf`,
  `compat/build-initramfs.sh`, and `compat/spike.py` boot the vendor rootfs
  with host kernel 7.2.15 over virtio-blk, no gdbstub. Chain:
  virtio-vga 1280×720 → `/dev/dri/card0` + `/dev/fb0` → Weston 1.10
  `drm-backend --use-pixman` → `fullscreen-shell` → `weston-simple-shm` →
  QMP PNG. Evidence: boot 2.85 s, probe bbox `515,235–764,484`, image
  `docs/screenshots/mode-c-probe.png`. Fidelity delta: fullscreen-shell, not
  the vendor IVI window manager (IVI surfaces need placement; P1-3).
- **2026-11-07 — P0-7 complete**: QEMU argv is deterministic:
  `-no-user-config -nodefaults -name vm-lab -uuid <fixed> -rtc base=utc`;
  repeated argv is identical, and managed boot + usb-discovery pass under
  `-nodefaults`. 138 unit tests.
- **2026-11-07 — P0-8 complete**: `--smp 1|2|4`, `--memory MiB` and `--apic`
  are recorded per run. Boot matrix in `docs/perf-smp-memory.md`: SMP 1 is
  fastest, SMP 4 had a 26 s outlier, APIC removal and 8 GiB memory showed no
  win. Defaults stay `-smp 1`, `-m 4096`, `noapic`; no regressions.
- **2026-11-07 — P0-9 complete**: `harness/failures.py` writes a
  `failure/summary.md` plus dmesg/process/mount/storage/Weston/QML/updater/
  tools/serial logs on FAIL or timeout, while QEMU is still alive;
  `--no-failure-bundle` opts out. Verified with a real `exit 7` run
  (`FAIL rc=7`, complete bundle). 142 unit tests.
- **2026-11-07 — P0-10 complete**: `launch.py doctor --graphics` checks KVM,
  QEMU >= 8.0, required devices/display backends, `debugfs`, tools
  contents/manifest, input/update images, free disk, run count, stale
  `vm-lab` QEMUs, and (graphics mode) host kernel/compat initramfs/modules/
  spike. Failures print `next_actions`. Fresh tools + graphics → ok; legacy
  tools → only `tools_manifest` fails with the rebuild command. 144 tests.
- **2026-11-07 — P0-11 complete**: scenarios support `expected_fail`
  (bool or storage-scoped) and `known_issue`; runs record
  `expected_fail`/`known_failure`/`known_issue`; `regress.py` separates
  `known_failures` from `new_failures`. `update-graphics` is expected-fail
  (Qt shutdown hang, probe link); flat `entropy-ready` is expected-fail;
  `updater-launch` carries the timeout-540 note. Real flat entropy run:
  `FAIL (known)`, summary `ok=true`, no new failures. 147 tests.
- **2026-11-07 — P1-1 complete**: `launch.py --kernel vendor|compat`
  (legacy vendor sub-modes still accepted); compat uses pinned-or-host kernel
  + initramfs, virtio-blk root, `lsm=smack`, no gdbstub; mode/fidelity/kernel
  paths recorded in `result.json`. Mode-aware bootstrap avoids vendor
  `modprobe`. Compat PASS: boot, usb-discovery, dbus-ready, environment-audit,
  storage-isolation; vendor boot/usb-discovery still PASS. 152 tests.
- **2026-11-07 — P1-2 complete**: `compat/kernel.lock.json` pins the
  installed kernel version, `vmlinuz`/config hashes, required module hashes
  and the initramfs recipe; `compat/pin-kernel.sh` records it.
  `build-initramfs.sh`, `launch.py --kernel compat`, and `doctor --graphics`
  verify it and refuse mismatches (`--allow-kernel-mismatch` is research-only).
  `compat/FIDELITY.md` documents deltas vs `4.1.27-abl`. Pinned build + boot
  PASS; doctor ok. 157 tests.
- **2026-11-07 — P1-3 complete**: `ui-smoke` is Mode C only and asserts
  Weston alive, a visible Wayland probe, a real QML `qmlscene` marker, and a
  non-black 1280×720 QMP frame (`requires_visible_frame`). Evidence:
  all checks PASS, bbox `515,235–764,484`,
  `docs/screenshots/mode-c-ui-smoke.png`. QML runs offscreen because the
  vendor QtWayland stack only has IVI integration; real QML on the compositor
  is P1-10. 162 tests.
- **2026-11-07 — P1-4 complete**: compat-only opt-in `--share DIR` mounts a
  host directory at `/media/host` over 9p (`security_model=none`); setup
  timing and path are recorded, mount failure stops the run, vendor mode
  rejects it. Host file readable in-guest; docs warn to use a disposable
  directory. 166 tests.
- **2026-11-07 — P1-5/P1-6 complete (protocol level)**: `--display gtk|vnc`
  plus `--vnc-display`; compat adds virtio tablet/keyboard. `launch.py input`
  (`--click`/`--key`) injects QMP `input-send-event`. Evidence: VNC :7
  listened; live VM accepted click 640,360 and `ret`, both ok. A
  UI-state-changing click still needs the P1-10 real QML/IVI surface; current
  ui-smoke QML is offscreen. 170 tests.
- **2026-11-07 — P1-8 complete**: `--label` in results; `list/show/extract/
  prune/gc` CLI. Prune defaults to dry-run, protects retained overlays and
  unsafe paths; `--apply` is explicit. Evidence: labeled run listed; dry-run
  reported 62 candidates with 800 protected; extraction produced a valid PNG.
  174 tests. The 2.7 GB backlog was deliberately not deleted.
- **2026-11-07 — P1-7 complete**: `--state DIR` persistent qcow2 overlays
  with a state lock; `--reset` returns to pristine backing. Drives use
  writethrough plus guest `sync`; backings unchanged. Evidence: write →
  reboot read → reset absent; backing size/mtime unchanged. Flat storage
  only. 178 tests.
- **2026-11-07 — P1-11 complete**: `harness_sources` hashes guest, probes,
  toolsroot scripts and compat sources (manifest excluded); a compat result
  records 73 source hashes. 179 tests.
- **2026-11-07 — P1-9 complete**: compat-only opt-in `--network` adds
  user-mode net with `restrict=on`, hostfwd 2222→22 and `virtio-net-pci`;
  vendor/conformance reject it, default remains `-nic none`. Guest eth0 at
  10.0.2.15 pinged the controlled gateway 10.0.2.2. Pin includes virtio_net.
  182 tests.
- **2026-11-07 — P1-10 complete (QML-error branch)**: `wifi-ui` installs the
  first-party WiFi payload from `--share` and evaluates patched
  `WifiPage.qml`; install/QML logs are emitted. Evidence: install PASS and
  captured errors `HMIEVENTS`/`AppHome_Enum` not installed. This is not a
  rendered page; visual content needs the AppHomeScreen runtime. 186 tests.
- **2026-11-07 — P1-12 complete**: `docs/RUNBOOK.md` consolidates both
  quickstarts, capability matrix, screenshots, daily workflow, troubleshooting
  and safety; README/DEVELOPMENT/README.local route to it and stale wording is
  removed. 186 tests unchanged.
- **2026-11-07 — P1-13 complete**: first full SCOURGE sync via
  `sync-to-scourge.sh --apply`; 113 files (700 KB) in `tools/vm/`, updated
  `docs/14-vm-lab.md` and the progress mirror. Policy audit clean (no
  OEM/binaries/exec bits/local paths/credentials; SPDX on code; pins for
  third-party). SCOURGE commit `a9d9351` pushed to `main`.
- **2026-11-07 — P2-1 complete**: `launch.py visual baseline|compare|list`
  writes/uses workspace-local baselines, reports changed pixels/ratio with a
  threshold and tolerance, and writes a diff PNG. Verified identical → 0;
  different frame → 22,115 pixels (2.4%) over 1%. 189 tests.
- **2026-11-07 — P2-5 complete**: compat-only `--audio` adds
  `intel-hda` + `hda-duplex` with a null host backend. Guest sees card 0 /
  Generic Analog; `aplay -D hw:0,0` playback returns 0. `dmix` default is
  absent; direct device documented. Pin includes HDA modules. 191 tests.
- **2026-11-07 — P2 milestone sync**: incremental SCOURGE commit `e7c45a3`
  pushed (116 files in `tools/vm/`) with visual regression, audio,
  state/runs/share, network/display/input/failure/provenance updates and the
  P2 runbook. Policy audit clean.
- **2026-11-07 — P2-6 plumbing complete, hardware blocked**: compat-only
  repeatable `--usb-host VENDOR:PRODUCT` with EHCI pinning and result
  metadata; security boundary documented. Host USB nodes are root-only, so
  in-guest visibility is not validated; argv/refusal tests pass. 193 tests.
- **2026-11-07 — P2-6 sync**: SCOURGE commit `1f09222` pushed with USB
  passthrough plumbing, test, RUNBOOK/security note and docs/14 update.
  Policy audit clean.
- **2026-11-07 — P2-2 complete**: persistent daemon
  `start/status/exec/console/screenshot/stop`, control/QMP/serial sockets,
  state lock and guest `sync` on stop. Evidence: boot 3.53 s, exec,
  1280×720 screenshot, console, state surviving stop/restart. 196 tests.
- **2026-11-07 — P2-10 complete**: `harness/governor.py` serializes whole
  regression suites on `runs/.vm-lab.lock` with a 600 s default wait and
  `--no-lock` opt-out; summary records `locked`. Two parallel boot suites
  both passed without EHCI contention. 198 tests.
- **2026-11-07 — P2-11 complete**: `--cache` on runs/daemon; persistent
  state forces `writethrough`. Boot benchmark: writeback 5.92/6.15 s,
  writethrough 7.23/5.77 s, directsync 46.26/44.93 s; keep writeback.
  199 tests.
- **2026-11-07 — P2-2/P2-10/P2-11 sync**: SCOURGE commit `e079e20`
  pushed (121 files in `tools/vm/`) with daemon, governor, cache modes and
  tests. Policy audit clean.
- **2026-11-07 — P2-4 documented no-win**: `egl-headless` + `virtio-vga-gl`
  boots the compat guest, but QMP screendump has no surface. Keep
  `virtio-vga` for screenshots; GTK+GL remains untested headless. 200 tests.
- **2026-11-07 — P2-4 sync**: SCOURGE commit `6fd8e2f` pushed with the
  egl-headless/virtio-vga-gl options, no-win documentation and test.
- **2026-11-07 — P2-9 complete (contract test)**: `can-smoke` mounts the
  existing CAN-sim payload, starts the system bus, and asserts READY/CALL/
  ACK for `SetCANFixedMicomRecv` and `SetCANMicomRecv` with argument values.
  Vendor run PASS; serial contains the full simulator log. 203 tests. This
  is a deterministic interface test, not real CAN timing/vehicle fidelity.
- **2026-11-07 — P2-7 slices complete**: `recovery-reboot`,
  `recovery-no-space`, `recovery-corrupt-media`,
  `recovery-usb-removal`, and `recovery-power-loss` (two-phase kill/reboot,
  marker recovery). All real runs PASS. Repeat-update/update-engine crash
  consistency remains.
- **Remaining:** P2-3 wcap (client absent), P2-7 repeat-update/update-engine
  crash consistency, P2-8 stock boot. P3 deferred.
- **2026-11-07 — P2-9/P2-7 sync**: SCOURGE commit `253bf08` pushed with
  CAN smoke, forced-reboot recovery, tests and docs (127 files in
  `tools/vm/`). Policy audit clean. The no-space addition is pending the next
  sync.
- **2026-11-07 — no-space sync**: SCOURGE commit `34e17a1` pushed with
  `recovery-no-space` and scenario-provided storage sizing (128 files in
  `tools/vm/`). Policy audit clean.
- **2026-11-07 — corrupt-media sync**: SCOURGE commit `0d81299` pushed with
  `recovery-corrupt-media`, tests and docs (130 files in `tools/vm/`).
- **2026-11-07 — USB-removal sync**: SCOURGE commit `8894274` pushed with
  `recovery-usb-removal`, QMP detach helper, tests and docs (131 files in
  `tools/vm/`). Policy audit clean.
- **2026-11-07 — P2-8 slice**: `vendor-systemd` boots the vendor rootfs with
  real systemd to Multi-User (`init_override` + `boot_marker`), records
  observed failed units, and is explicitly partial-boot only. Real run PASS.
  215 tests.
- **2026-11-07 — P2-7 repeat-update (media slice)**: `recovery-repeat-update`
  verifies the stick, injects corruption, detects the manifest failure,
  restores from a local backup, re-verifies and rediscovers the media. Real
  run PASS with five markers; the AppUpgrade engine's repeat path is out of
  scope (provisioned credentials). 216 tests.
- **2026-11-07 — P2-8 deeper (D-Bus/ordering)**: `vendor-systemd-dbus`
  prepares the missing-initramfs runtime layout in the research shell, execs
  systemd as PID 1, and requires the D-Bus socket/service before Multi-User
  (socket/service startup in order, not on-demand activation).
  Real run PASS with ordered evidence; only `System service for micommanager`
  failed (vehicle hardware absent). Lab fixture, not stock/esinit. 223 tests.
- **2026-11-07 — P2-9 slice (vehicle state)**: `vehicle-state` extends the
  micom simulator with lab-defined speed/gear/ignition/battery/doors/climate/
  outside decoding, clamp evidence, a hostile-range guard, bulk retention and
  a lab GetState/Reset interface. Real run PASS; `can-smoke` still PASS. Lab
  mapping, not a vendor DBC. 228 tests.
- **2026-11-07 — P2-10 extension (direct runs/daemon)**: `launch.py run`,
  `recovery-power-loss` and the persistent daemon now share
  `runs/.vm-lab.lock`; `--lock-timeout`/`--no-lock` on one-shot boots,
  daemon start capped by the ready timeout, and `regress.py` children use
  `--no-lock` to avoid self-deadlock. The holder record is contention-safe,
  non-finite timeouts are rejected, and a parent-side start lock prevents
  concurrent starts of one daemon dir. Live evidence: second run refused,
  concurrent daemon start refused, lock-holding run PASS, regress PASS with
  `locked: true`/`suite_lock`, daemon start/exec/stop. 233 tests.
- **2026-11-07 — P2-11 extension (CPU pinning)**: `--pin-cpu N` on one-shot
  runs and `daemon start`, affinity-mask validated and recorded. Benchmark:
  unpinned mean 4.240 s vs pinned 4.176 s over three warm boots — a small
  consistent gain at n=3, too small for a default, so opt-in only.
  `docs/perf-smp-memory.md` updated. 239 tests.
- **2026-11-07 — plan audit (feasible P2 exhausted)**: final locked regression
  suite (`boot`, `vendor-systemd-dbus`, `vehicle-state`,
  `recovery-repeat-update`) all PASS; 239 tests (13 skipped); doctor green;
  sync self-test and `--check` clean. Remaining items are blocked:
  - **P2-3 wcap**: the rootfs ships only `wcap-decode`; there is no wcap
    recorder client or `wcap.so` module, and no Weston 1.10 source/build in
    the lab.
  - **P2-7 AppUpgrade-engine repeat**: needs provisioned device credentials;
    the media-level repeat slice is covered.
  - **P2-8 esinit/stock**: the reconstructed rootfs has no `esinit`
    executable (only helper scripts), and the vendor initramfs/boot chain is
    absent. The systemd/D-Bus partial-boot slices are the feasible scope.
  - **P2-9 real DBC mapping**: no vendor DBC/signal database is available;
    the lab-defined vehicle model is the deterministic slice.
  - **P2-6 hardware validation**: no WiFi/BT/CAN dongle is attached and the
    host `/dev/bus/usb` nodes are root-only; plumbing is complete but the
    hardware validation is blocked.
- **2026-11-14 — P3-2 opportunistic (gdbstub/panic)**: `patch_sdhci` retries
  transient connects, validates all replies and the breakpoint trap, and
  records connect/stop evidence; boot readiness fails fast on a guest kernel
  panic. Fake-stub tests cover the handshake and failure modes. Real boot,
  vendor-systemd-dbus and daemon start/stop PASS. Known-issue probes now
  resolve in both the VM and public layouts. 247 tests.
- **2026-11-14 — daemon boot diagnostics**: a failed `daemon start` now keeps
  `serial_tail` and `qemu_returncode` in status, and the CLI error includes
  the serial tail. `daemon._serial_tail` is bounded and unit-tested. 248
  tests.
- **2026-11-14 — automated benchmark**: `bench.py` runs a scenario N times
  under the global lock, keeps per-run logs and writes
  `runs/bench-<id>/bench.json` with mean/median/min/max; nonzero exit if any
  run fails. Two-run `boot` smoke PASS (6.748/6.775 s). 253 tests.
- **2026-11-14 — daemon failure e2e + bench matrix**: a fake-QEMU
  `daemon start` records `serial_tail`/`qemu_returncode` and surfaces the
  tail; `bench.py --matrix` compares cache modes and optional pinned CPUs
  with an unpinned baseline, accepts `--kernel vendor|compat`, and has a
  failure-path test that still writes `bench.json`/exits 1. `--compare`
  flags relative mean regressions (demo +7.15% → REGRESSED, rc=1).
  Four-cell smoke PASS. 260 tests.
- **2026-11-14 — benchmark metrics + dry-run**: bench.json records boot,
  readiness and scenario metrics; `--compare --metric` selects one, with
  legacy fallbacks and an empty-comparison failure. `launch.py run --dry-run`
  prints the QEMU argv and records `DRY-RUN` without booting or locking.
  Bench adds `--warmup N` and `source` provenance. 268 tests.
- **2026-11-14 — scenario-contract validation**: `harness/scenarios.py`
  validates all 25 scenario contracts (checks, requirements, modes,
  blockers, storage, probes, transitions) and doctor reports a `scenarios`
  check. 272 tests.
- **2026-11-14 — bounded failure bundles**: failure-bundle collection has a
  45 s total deadline; wedged sections are skipped while serial tails and
  summary still land. 273 tests.
- **2026-11-14 — result schema validation**: `harness/result_schema.py`,
  `launch.py check-run`, `show --strict`, and schema fields/markers in
  `list`; `check-run --all` and doctor report bulk schema health (current
  corpus: 1181 valid, 159 legacy, 0 invalid, 66 result-less); real run
  validates with schema 3 and zero problems. 279 tests.
- **2026-11-14 — daemon state-survival test**: gated two-boot integration
  test writes a marker through one daemon, stops it, restarts on the same
  `--state`, and verifies the marker survives; real run PASS (52.6 s).
  280 tests (14 skipped).
- **2026-11-14 — QMP screenshot regression test**: gated `ui-smoke` run
  captures a real QMP frame, baselines it, verifies zero-diff, then perturbs
  a copy and requires a failure. Real run PASS (20.7 s). 281 tests
  (15 skipped).
- **2026-11-14 — bench schema validation**: `validate_bench` covers the
  generated benchmark document and legacy compatibility; `bench.py` writes
  `schema_version: 1`, validates after writing, and rejects malformed
  comparisons with rc=2. 283 tests.
- **2026-11-14 — end-to-end benchmark comparison test**: two real boots,
  self/permissive comparisons at rc=0 and a mean-doubled candidate at
  rc=1/REGRESSED; mutates summary+metrics and cleans bench dirs. Real run
  PASS (12.4 s). 284 tests (16 skipped).
- **2026-11-14 — daemon diagnostics test**: opt-in test verifies command-log
  capture, console serial tail, status reachability/QEMU/serial bytes/lock,
  and guest rc=3 propagation. Real run PASS (7.6 s). 285 tests (17 skipped).
- **2026-11-14 — real benchmark matrix test**: opt-in four-cell
  writeback/writethrough × unpinned/pinned run asserts variants, rows,
  summary keys and metrics; real run PASS (27.7 s). 286 tests (18 skipped).
- **2026-11-14 — QMP failure diagnostics + exit-code fix**: opt-in test
  unlinks the QMP socket before capture, requiring FAIL/qmp_error/cleanup.
  Fixed `run()` to return the rc after `finally` updates, so CLI exit codes
  now match result.json. 287 tests (19 skipped).
- **2026-11-14 — daemon screenshot artifact test**: capture through the
  daemon, validate PNG metadata/dimensions/size and copy cleanup; real run
  PASS (9.3 s). Cumulative 90 VM commits; 288 tests (20 skipped).
- **2026-11-14 — daemon screenshot failure test**: unlink the daemon QMP
  socket, require a QMP diagnostic/no artifact while the daemon remains
  healthy, then stop and verify QEMU is gone. Real run PASS (23.0 s).
  Cumulative 91 VM commits; 289 tests (21 skipped).
- **2026-11-14 — daemon dead-QEMU recovery test**: kill QEMU, detect dead
  status, wait for process cleanup, restart in the same directory and verify
  exec. Real run PASS (14.0 s). Cumulative 92 VM commits; 290 tests
  (22 skipped).
- **2026-11-14 — stale control-socket recovery**: request fails fast for a
  missing socket after ready, with a ~0.5 s grace; gated test verifies status
  diagnostics, exec failure, stale-daemon termination and clean restart. Real
  run PASS (26.0 s). Cumulative 93 VM commits; 292 tests (23 skipped).
- **2026-11-14 — daemon SIGKILL recovery + token ledger**: SIGKILL the
  daemon, require QEMU parent-death reaping, unreachable status and clean
  restart; real run PASS (14.3 s). 293 tests (24 skipped); 94 VM commits.
  Available OpenCode session token evidence is recorded in NOTES (15.06M
  non-cache; 806M including cache reads at last query).
- **2026-11-14 — persistent state across daemon SIGKILL**: write marker,
  SIGKILL daemon/QEMU, restart same `--state`, verify marker and lock
  release. Real run PASS (14.1 s). 294 tests (25 skipped); 95 VM commits.
- **2026-11-14 — daemon exec timeout recovery**: overlong exec fails with a
  completion-timeout diagnostic and the daemon accepts a subsequent exec.
  Real run PASS (11.1 s). 295 tests (26 skipped); 96 VM commits.
- **2026-11-14 — daemon state reset test**: marker written to persistent
  state is removed after `--reset`; real run PASS (17.7 s). 296 tests
  (27 skipped); 97 VM commits.
- **2026-11-14 — real warmup/provenance benchmark test**: one warmup + one
  measured boot, schema-valid document, PASS rows, source provenance and
  metrics. Real run PASS (14.1 s). 297 tests (28 skipped); 98 VM commits.
- **2026-11-14 — daemon state-lock contention**: external `state.lock`
  holder makes start fail with state-busy and no QEMU; release then verifies
  clean start/exec/stop. Real run PASS (7.7 s). 298 tests (29 skipped); 99
  VM commits.
- **2026-11-14 — daemon stop during in-flight exec**: stop waits at most
  1 s for the guest lock, cuts off a 20 s exec, kills QEMU and reports
  stopped. Real run PASS (9.5 s). 299 tests (30 skipped); 100 VM commits.
- **2026-11-14 — QMP input integration**: compat daemon receives a real key
  and absolute click; responses and QEMU health verified. Real run PASS
  (5.2 s). 300 tests (31 skipped); 101 VM commits.
- **2026-11-14 — duplicate daemon start guard**: second start fails
  "already running" without disturbing the original; exec/status verified.
  Real run PASS (8.6 s). 301 tests (32 skipped); 102 VM commits.
- **2026-11-14 — daemon screenshot path boundary**: outside-directory
  screenshot request rejected, no file, daemon remains healthy. Real run
  PASS (6.7 s). 302 tests (33 skipped); 103 VM commits.
- **2026-11-14 — compat benchmark integration**: real `--kernel compat` run,
  schema/PASS/metrics assertions. Real run PASS (4.1 s). 303 tests (34
  skipped); 104 VM commits.
- **2026-11-14 — daemon state-backing integrity**: wrong backing rejected
  before QEMU; error status has no QEMU. Real run PASS (0.3 s). 304 tests
  (35 skipped); 105 VM commits.
- **2026-11-14 — daemon corrupt-state recovery**: corrupted overlay fails
  before QEMU; `--reset` rebuilds and starts cleanly. Real run PASS (14.6 s).
  305 tests (36 skipped); 106 VM commits.
- **2026-11-14 — real failure-bundle integration**: guest exit 7 produces a
  bundle with summary/dmesg/serial tail and cleanup; summary now includes a
  guest-output tail. Real run PASS (9.8 s). 306 tests (37 skipped); 107 VM
  commits.
- **2026-11-14 — daemon concurrent exec**: two simultaneous execs are
  serialized; both succeed with isolated output and the daemon stays ready.
  Real run PASS (8.6 s). 307 tests (38 skipped); 108 VM commits.
- **2026-11-14 — QMP input validation**: out-of-bounds click and invalid
  qcode fail cleanly while the daemon stays healthy. Real run PASS (5.2 s).
  308 tests (39 skipped); 109 VM commits.
- **2026-11-14 — daemon corrupt-status recovery**: bad status.json does not
  crash; exec/stop/restart recover. Real run PASS (13.4 s). 309 tests
  (40 skipped); 110 VM commits.
- **2026-11-14 — one-shot state persistence/reset**: marker survives two
  runs and disappears after `--reset`. Real run PASS (18.8 s). 310 tests
  (41 skipped); 111 VM commits.
- **2026-11-14 — one-shot state-lock contention**: held state.lock fails a
  run before QEMU; release allows clean run. Real run PASS (6.2 s). 311 tests
  (42 skipped); 112 VM commits.
- **2026-11-14 — daemon post-stop diagnostics**: idempotent stop; stopped/
  unreachable status; exec/screenshot fail fast; clean restart. Real run
  PASS (16.1 s). 312 tests (43 skipped); 113 VM commits.
- **2026-11-14 — daemon screenshot copy failure**: failed copy cleans the
  capture and reports a clear error; daemon remains healthy. Real run PASS
  (6.7 s). 313 tests (44 skipped); 114 VM commits.
- **2026-11-14 — benchmark source-mismatch diagnostics**: compare reports
  git_head match/warning and optional strict failure. Real two-boot test
  PASS (11.7 s). 314 tests (44 skipped); 115 VM commits.
- **2026-11-14 — screenshot copy-failure restart**: failed copy leaves the
  daemon healthy; stop/restart/exec in the same dir succeeds. Real run PASS
  (14.5 s). 314 tests (44 skipped); 116 VM commits.
- **2026-11-14 — failure-bundle opt-out**: exit-7 run with
  `--no-failure-bundle` fails/cleans up without bundle metadata. Real run
  PASS (5.6 s). 315 tests (45 skipped); 117 VM commits.
- **2026-11-14 — screenshot symlink escape check**: in-tree symlink to an
  outside path is rejected with no artifact; daemon healthy. Real run PASS
  (7.7 s). 315 tests (45 skipped); 118 VM commits.
- **2026-11-14 — console missing-serial test**: deleted serial.log produces
  a clear console error; exec/status/stop remain healthy. Real run PASS
  (8.2 s). 316 tests (46 skipped); 119 VM commits.
- **2026-11-14 — dry-run state lock release**: dry run builds state overlays
  and releases the lock; subsequent real run succeeds. Real run PASS (6.3 s).
  317 tests (47 skipped); 120 VM commits.
- **2026-11-14 — matrix+warmup benchmark**: two variants with warmup and
  measured PASS rows, schema and metrics validated. Real run PASS (25.8 s).
  318 tests (48 skipped); 121 VM commits.
- **2026-11-14 — one-shot state-backing mismatch**: wrong backing fails
  before QEMU; result FAIL/no qemu_pid. Real run PASS (0.1 s). 319 tests
  (49 skipped); 122 VM commits.
- **2026-11-14 — daemon missing-config recovery**: deleted config.json does
  not block stop; restart recreates it. Real run PASS (13.0 s). 320 tests
  (50 skipped); 123 VM commits.
- **2026-11-14 — read-only screenshot copy failure**: copy fails cleanly,
  capture removed, daemon healthy. Real run PASS (26.3 s). 321 tests
  (51 skipped); 124 VM commits.
- **2026-11-14 — dry-run boot-lock bypass**: dry runs complete while the
  global lock is held, with DRY-RUN/no QEMU. Real run PASS (0.15 s). 322
  tests (52 skipped); 125 VM commits.
- **2026-11-14 — one-shot missing-overlay rebuild**: deleted state overlay
  is recreated and loses the marker. Real run PASS (12.7 s). 323 tests
  (53 skipped); 126 VM commits.
- **2026-11-14 — daemon missing-status recovery**: deleted status.json does
  not block status/exec/stop/restart. Real run PASS (15.7 s). 324 tests
  (54 skipped); 127 VM commits.
- **2026-11-14 — daemon command-log corruption**: log failures no longer
  discard exec results; response records `log_error`; test uses a directory
  in place of the log. Real run PASS (6.9 s). 325 tests (55 skipped); 128 VM
  commits.
- **2026-11-14 — QMP right-click coverage**: right-button absolute click
  verified with a live compat daemon. Real run PASS (4.4 s). 326 tests
  (56 skipped); 129 VM commits.
- **2026-11-14 — daemon command-log rotation**: `--command-log-max` caps
  and rotates `daemon-commands.log` once; unit+gated coverage at a 256-byte
  cap. 326 tests + 1; 130 VM commits.
- **2026-11-14 — benchmark matrix validation**: matrix CPUs checked against
  affinity before the lock; duplicate variants collapsed; invalid CPU exits 2
  with no bench dir. 331 tests; 131 VM commits.
- **2026-11-14 — verdict/rc consistency**: schema enforces PASS/DRY-RUN rc 0,
  BLOCKED rc 77 + blockers, FAIL nonzero rc; corpus clean. 332 tests; 132 VM
  commits.
- **2026-11-14 — vehicle-state fail-closed**: unknown D-Bus method must
  return `UnknownMethod`; real scenario PASS on eight checks; 332 tests;
  133 VM commits.
- **2026-11-14 — can-smoke fail-closed**: unknown CAN method must return
  `UnknownMethod`; real run PASS on five checks; 332 tests; 134 VM commits.
- **2026-11-14 — clean daemon CLI errors**: exec/screenshot failures print
  `ERROR:` and exit 1 (no usage dump); gated failure paths re-verified. 332
  tests; 135 VM commits.
- **2026-11-14 — list schema filter**: `list --schema` filters by
  ok/legacy/invalid/missing. 333 tests; 136 VM commits.
- **2026-11-14 — daemon control protocol robustness**: unknown
  action/malformed JSON rejected without disturbing the daemon. 334 tests;
  137 VM commits.
- **2026-11-14 — scenario metadata validation**: boot/exit markers,
  expected_fail, power-loss/USB-removal metadata and numeric bounds checked;
  25 scenarios valid. 334 tests; 138 VM commits.
- **2026-11-14 — compat audio playback**: gated HDA-card + hw:0,0 playback
  PASS. 335 tests; 139 VM commits.
- **2026-11-14 — daemon restart command**: restart reuses config.json and
  produces a new QEMU PID with working exec. 336 tests; 140 VM commits.
- **2026-11-14 — daemon restart --reset**: discards state on restart and is
  rejected without `--state`; marker and error gated tests PASS. 338 tests;
  141 VM commits.
- **2026-11-14 — restart argv extraction**: stored-config mapping is a pure
  function with full unit coverage; gated restart re-verified. 339 tests;
  142 VM commits.
- **2026-11-14 — daemon restart edge cases**: restart-while-stopped works;
  corrupt config fails clearly without QEMU. 340 tests; 143 VM commits.
- **2026-11-14 — console line clamping**: zero/negative tails clamp to one
  line; unit coverage. 341 tests; 144 VM commits.
- **2026-11-14 — daemon list**: lists daemon dirs with recorded state,
  daemon/QEMU liveness and kernel/state config; unit + gated coverage.
  343 tests; 145 VM commits.
- **2026-11-14 — daemon list stale marker**: ready/starting records with a
  dead daemon process show `STALE`; unit + gated coverage. 343 tests; 146 VM
  commits.
- **2026-11-14 — daemon list --fail-stale**: scriptable stale detection with
  exit 1; CLI tests. 344 tests; 147 VM commits.
- **2026-11-14 — benchmark row rc agreement**: PASS with nonzero rc becomes
  FAIL in warmup/measured rows. 345 tests; 148 VM commits.
- **2026-11-14 — benchmark child validation**: child result.json schema is
  enforced per row; failures retain schema_problems. 346 tests; 149 VM
  commits.
- **2026-11-14 — bench row/variant consistency**: rows/warmups must match
  benchmarked scenarios, declared variants and repeat/warmup bounds. 347
  tests; 150 VM commits.
- **2026-11-14 — bulk benchmark schema health**: doctor validates every
  bench.json; unit coverage. 348 tests; 151 VM commits.
- **2026-11-14 — visual tolerance bounds**: tolerance restricted to 0..255;
  unit coverage. 349 tests; 152 VM commits.
- **2026-11-14 — daemon exec timeout validation**: finite/positive required;
  0/-1/nan/inf rejected up front. 350 tests; 153 VM commits.
- **2026-11-14 — bench compare accepts directories**: `--compare` takes
  bench dirs or JSON paths. 352 tests; 154 VM commits.
- **2026-11-14 — check-bench**: per-document benchmark schema validation
  CLI with JSON report and 0/1 exit. 353 tests; 155 VM commits.
- **2026-11-14 — check-bench --all**: bulk benchmark validation CLI; 353
  tests; 156 VM commits.
- **2026-11-14 — benchmark shape comparison**: cross-shape comparisons are
  flagged and optionally rejected. 354 tests; 157 VM commits.
- **2026-11-14 — profile validation**: doctor validates profile contracts
  and conformance no-bypass; tests cover malformed/missing/extra. 357 tests;
  158 VM commits.
- **2026-11-14 — frame-limit boundary**: overflow write logged/dropped,
  decoded state unchanged; real vehicle-state PASS on nine checks. 357 tests;
  159 VM commits.
- **2026-11-14 — screenshot retention bound**: `--screenshot-keep` prunes
  daemon captures; unit + gated coverage. 359 tests; 160 VM commits.
- **2026-11-14 — regression summary diagnostics**: suite rows carry
  guest_rc/error/failures/checks; real two-scenario suite PASS. 361 tests;
  161 VM commits.
- **2026-11-14 — daemon start timeout reaping**: failed readiness terminates
  and reaps the child; PID test + normal start/exec/stop re-verified. 362
  tests; 162 VM commits.
- **2026-11-14 — check-scenario**: per-contract CLI validation with JSON
  report and 0/1 exit. 363 tests; 163 VM commits.
- **2026-11-14 — check-profile**: per-profile CLI validation with JSON
  report and 0/1 exit. 364 tests; 164 VM commits.
- **2026-11-14 — benchmark Mode C wiring**: mode/share/visible-frame
  requirements honored; real ui-smoke compat bench PASS. 365 tests; 165 VM
  commits.
- **2026-11-14 — provenance validation**: images/overlays/harness_sources
  structures checked; corpus clean. 366 tests; 166 VM commits.
- **2026-11-14 — status artifact counters**: command log bytes and screenshot
  count in daemon status; gated assertions. 366 tests; 167 VM commits.
- **2026-11-14 — power-loss helper integration**: two-phase helper PASS with
  marker/killed/recovered evidence. 367 tests; 168 VM commits.
- **2026-11-14 — result directory integrity**: current-schema run_dir must
  match the containing directory; corpus clean. 368 tests; 169 VM commits.
- **2026-11-14 — visual name hardening**: path-like baseline names rejected.
  369 tests; 170 VM commits.
- **2026-11-14 — benchmark duplicate rejection**: duplicate variants/rows/
  warmups are invalid. 370 tests; 171 VM commits.
- **2026-11-14 — list state filter**: daemon list can filter by state/stale.
  371 tests; 172 VM commits.
- **2026-11-14 — bench-only result accounting**: benchmark dirs are separate
  from missing runs. 371 tests; 173 VM commits.
- **2026-11-14 — state mode guard**: vendor/compat state reuse requires
  `--reset`; unit + gated coverage. 373 tests; 174 VM commits.
- **2026-11-14 — check-scenario --all**: bulk scenario validation CLI;
  374 tests; 175 VM commits.
- **2026-11-14 — check-profile --all**: bulk profile validation CLI; 375
  tests; 176 VM commits.
- **2026-11-14 — exec output cap**: tail-limited output with truncation
  warning; unit + gated coverage. 377 tests; 177 VM commits.
- **2026-11-14 — list artifact counters**: daemon list reports command-log
  bytes and screenshot count. 377 tests; 178 VM commits.
- **2026-11-14 — restart preserves caps**: exec truncation and screenshot
  retention still apply after restart. 378 tests; 179 VM commits.
- **2026-11-14 — limit validation coverage**: zero/negative daemon limits
  rejected before boot. 379 tests; 180 VM commits.
- **2026-11-14 — constant-memory bbox**: screenshot scanning avoids per-pixel
  lists; unit coverage. 380 tests; 181 VM commits.
- **2026-11-14 — QMP button validation**: library rejects unknown pointer
  buttons. 381 tests; 182 VM commits.
- **2026-11-14 — click parsing**: clear `--click X,Y` validation. 382 tests;
  183 VM commits.
- **2026-11-14 — show consistency**: `show --strict` uses validate_file.
  382 tests; 184 VM commits.
- **2026-11-14 — bounded console tail**: block-wise tail reads and byte-based
  follow. 383 tests; 185 VM commits.
- **2026-11-14 — CLI argument validation coverage**: bench threshold and
  regress repeat/timeout/storage guards tested. 386 tests; 186 VM commits.
- **2026-11-14 — counters across restart**: status counters reset and
  recompute. 387 tests; 187 VM commits.
- **2026-11-14 — order-insensitive bench shape**: no false mismatch on
  reordered scenarios/variants. 388 tests; 188 VM commits.
- **2026-11-14 — capped output logging**: capped exec text is stored/rotated
  within the log cap. 389 tests; 189 VM commits.
- **2026-11-14 — status caps**: active log/screenshot/exec caps visible in
  status. 389 tests; 190 VM commits.
- **2026-11-14 — restart config guard**: invalid stored config fails before
  stopping a healthy daemon. 390 tests; 191 VM commits.
- **2026-11-14 — restart pin guard**: unavailable stored pin fails before
  stop. 390 tests; 192 VM commits.
- **2026-11-14 — restart preserves log cap/pin**: config+status assertions.
  390 tests; 193 VM commits.
- **2026-11-14 — gated list filters**: ready/stopped filters against a live
  daemon. 390 tests; 194 VM commits.
- **2026-11-14 — evidence schema**: storage/power-loss/USB-removal blocks
  validated. 391 tests; 195 VM commits.
- **2026-11-14 — list caps**: daemon list reports stored resource caps.
  391 tests; 196 VM commits.
- **2026-11-14 — list limit validation**: negative limits rejected; zero
  returns empty. 392 tests; 197 VM commits.
- **2026-11-14 — screenshot schema**: screenshot/artifact/QMP evidence
  validated. 393 tests; 198 VM commits.
- **2026-11-14 — patch/phase/audit schema**: evidence blocks validated.
  394 tests; 199 VM commits.
- **2026-11-14 — lock/bundle schema**: lock and failure-bundle evidence
  validated. 395 tests; 200 VM commits.
- **2026-11-14 — manifest/pin schema**: tools-manifest and compat-pin
  evidence validated. 396 tests; 201 VM commits.
- **2026-11-14 — runtime provenance schema**: QEMU/runtime/options/state/
  share blocks validated. 397 tests; 203 VM commits.
- **2026-11-15 — live car ground-truth capture**: root SSH access to the
  actual `prm-gen-5` head unit produced a 14 GB core read-only dump plus a
  3 GB non-map navi archive (maps omitted): rootfs/log_data/update/rw_data/
  vr/space/Data/voicememo tar archives, raw p1/p2/p3/p5/p6/p7/p16/boot0/
  boot1 images, AppUpgrade/vDM binaries, real `esinit` and SMACK rules,
  systemd/D-Bus/CAN/PCI/USB runtime evidence, AppNavi/CANService/navi UI
  assets.
  Archives verified (`SHA256SUMS`, all tar listings clean; live-log `file
  changed` warnings only). Full dump is NAS-local; only a sanitized index is
  committed. This removes the P2-8 reconstruction gap (real `esinit` and boot
  chain; no separate initramfs), supplies the P2-7 update engine/public key/
  state/logs, and documents the P2-9 CAN service topology. P2-3 still lacks a
  recorder (`wcap-decode` only); P2-6 still needs hardware. See
  `docs/car-capture-20261115.md`.
- **2026-11-15 — capture validator**: `launch.py check-capture <dir>
  [--verify-hashes]` validates a car ground-truth dump (layout, required
  files, sums, optional navi2 sums) without extracting target data; absolute
  sums paths are normalized.  Nine tests; real USB capture reports 9 archives,
  9 partitions, 40 hash entries.  Hash targets must resolve inside the
  capture root; `../`/symlink escapes are rejected; `--reject-maps` turns
  map warnings into failures; unlisted archives/partitions are rejected.
  408 tests; doctor green.
- **2026-11-15 — vendor esinit + local rootfs**: `vendor-esinit` boots the
  real `/lib/systemd/esinit` as PID 1 and requires the non-FDE decision and
  fstab selection (`FDE SUPPORT: No`, `use fstab for non FDE`) via the new
  `boot_markers` contract. A traced run reaches `modprobe fan`, whose
  `lge-fan` driver attach sleeps in `__driver_attach` without micom/thermal
  hardware, so systemd is not reached; documented as a partial boot.
  `--rootfs PATH` selects a local vendor rootfs base (OEM image outside git)
  instead of the network-backed default and is shared by `run`, `doctor` and
  `daemon start`. Real run PASS; 419 tests (71 skipped); doctor green with
  both the default and a local base.
- **2026-11-15 — P2-9 captured CAN layouts**: the micom simulator now uses
  128-bit frames and decodes the captured CANService IDs/layouts:
  `0x1ab` Gen3High speed/gear, `0x2fc` battery temperature, `0x2b0`
  steering and Gen2 `0x56e`/`0x55a`. The `vehicle-state` run asserts real
  values, the `(raw+1) > 0x3fe` refusal and the Gen2 sentinel; 12 checks
  PASS in a real boot. Lab frames and the no-DBC limitation remain explicit.
- **2026-11-15 — P2-7 offline media gate**: `check-update <dir|image>` parses
  the real `IONIQ5_EU.ver` package map and `MANIFEST.sha256`, enforces path
  confinement/duplicates and optionally verifies hashes or declared sizes.
  It never decrypts, extracts or runs the updater. The captured
  `update-k.img` passes with 35 entries and 2 manifest targets; 12 new tests.
  431 tests (72 skipped); doctor green.
- **2026-11-15 — P2-7 DM/RDM tree gate**: `check-dm-tree <tree.xml>
  [--compare other]` validates the FUMO object (`State`, `PkgVersion`,
  `PkgURL`), account address/port and `APPSRV`/`CLIENT` auth fields, rejects
  DTD/entities, and never emits addresses, account names or auth values.
  `--compare` reports credential-redacted leaf-path diffs; the stock and
  update trees are identical. 10 new tests; 441 tests (73 skipped); doctor
  green.
- **2026-11-15 — P2-7 Mode V update preflight**: `update-preflight` mounts
  `update-k.img` read-only in the vendor rootfs, validates the package-map
  grammar/paths/sizes, verifies `MANIFEST.sha256`, requires an opaque
  (encrypted) payload and asserts the updater was not launched. Real run PASS
  with all five checks in about six seconds; 1 new probe test. 444 tests
  (73 skipped); doctor green.
- **2026-11-15 — P2-8 esinit fixture to Multi-User**: `vendor-esinit-fixture`
  prepares the missing `/var`/passwd runtime layout, supplies an empty
  `/etc/fstab` and installs a wrapper that skips only `modprobe fan`, then
  hands PID 1 to the real esinit. Real run PASS in about 16 s through
  `OEM Type:`, systemd and `Reached target Multi-User System`; only
  `micommanager` and `nua.service` remain failed. Lab fixture, not stock
  boot. 3 new tests; 447 tests (73 skipped); doctor green.
- **2026-11-15 — P2-7 negative media preflight**: `update-preflight-negative`
  sets `UPDATE_PREFLIGHT_NEGATIVE=1`, mounts the disposable USB overlay
  read-write, proves a wrong declared size, a `..` package path and a
  corrupted manifest hash are rejected, restores the files and re-verifies.
  Real run PASS with nine checks in about six seconds; 3 new tests. 450 tests
  (73 skipped); doctor green.
- **2026-11-15 — P2-7 FUMO exchange model**: `fumo-exchange` models OMA FUMO
  states 10/20/30/40 with strict transitions, package version/URL/size/hash
  admission, a mock DM token endpoint and injected download/install failures.
  Canonical exchange ends at Idle with version 8; install failure stays
  Downloaded for retry. Model only, not dmengine/SyncML. 18 new tests; 468
  tests (73 skipped); doctor green.
- **2026-11-15 — P2-7 update-state audit**: `check-update-state
  <dir|image>` validates updateVersionInfo/FUMO timing/install params/
  dm_state/scheduled date and cross-checks the RDM tree FUMO state, without
  printing URLs or credentials. The captured `/update` passes with version
  `5W.XXX.S5W_L.001.001.260128`, FUMO state 10 and dm_state 0. 10 new tests;
  478 tests (74 skipped); doctor green.
- **2026-11-15 — P2-7 dmengine startup**: `dmengine-startup` boots Mode C,
  creates the 932-byte DMCDEVINFO SysV segment with a lab helper, rewrites the
  captured tree/config to lab/localhost values and runs the real dmengine.
  Real run PASS: FUMO and SCOMO plugins initialize and `DevID len 24` is
  accepted; no production address. 3 new tests; 481 tests (74 skipped);
  doctor green. Session triggering remains the next gate.
- **2026-11-15 — P2-7 scripted FUMO exchange**: `fumo-exchange --script
  FILE` runs per-step download/install/failure/reset operations with
  before/after state and fail-closed error records. The MOF trigger
  investigation reached the vendor `recvDM_01` handler and event 93 but no
  HTTP session yet. 5 new tests; 486 tests (74 skipped); doctor green.
- **2026-11-15 — P2-7 MOF notification codec**: `mof-notify` decodes and
  builds the `msgtype=4&cor=<base64>` device/version notification with VIN,
  previous/next versions and update id; server hosts are never printed. The
  captured notification decodes to a 17-character VIN and 250226 -> 250604.
  This supplies the `recvDM_01` input; the OEM session callback remains the
  blocker. 5 new tests; 491 tests (75 skipped); doctor green.
- **2026-11-15 — P2-7 dmengine OEM queue codec**: traced the vendor SysV
  queue (key `0xd54`): dmengine emits mtype `0x48` events and waits for mtype
  `0x36` commands; 1048-byte payload with code at 0, fields at 8/16 and text
  at 32. Added `dmengine-queue` encode/decode. 5 new tests; 496 tests (75
  skipped); doctor green. AppDMClient's startFumoUpdate command values remain
  the session gate.
- **2026-11-15 — P2-7 queue trace decoder**: `dmengine-queue trace --file`
  parses `msgsnd`/`msgrcv` lines from strace logs (including partial 300-byte
  captures). A phase4/updater-launch trace showed AppDMClient consuming
  dmengine events on key 0xd54 (and its own key 0xe9b) but sending no type
  0x36 command, so the missing AppDMClient event source is confirmed. 3 new
  tests; 499 tests (75 skipped); doctor green.
- **2026-11-15 — synthetic update-media builder**: `make-update-media`
  creates a vendor-4.1-mountable ext4 stick with lab `.ver`, manifest and
  opaque payload. Both `update-preflight` and its negative variant run PASS
  without `update-k.img`; the vendor kernel rejects default
  `metadata_csum`/`64bit` features, so the builder pins 4K/256-byte
  no-checksum features. 3 new tests; 502 tests (75 skipped); doctor green.
- **2026-11-15 — P2-7 OEM queue lab handler**: `dmengine-oem-queue` runs the
  real dmengine with `mock-oem-queue`, sends a type-0x36 command and receives
  event 66 after a MOF-bus-aware `recvDM_01`. Real run PASS with six checks.
  AppDMClient policy/HTTP update remains the gate. 3 new tests; 505 tests
  (75 skipped); doctor green.
- **2026-11-15 — device-model regression**: `device-model` asserts the QEMU
  Q35 host bridge, SDHCI root (`mmcblk0`), ICH9 LPC/SATA and no virtio in the
  vendor kernel. Real run PASS; 3 new tests; 508 tests (75 skipped); doctor
  green. Documented as substrate coverage, not BXT equivalence.
- **2026-11-15 — AppDMClient fota callback reproduced**: `dmclient-fota-events`
  runs the updater-launch path, then calls
  `sendEventToDMClientFromAppUpgrade(0/1/2)` on `/fotaInterface`; the running
  AppDMClient emits real type-0x36 commands `0x28/0x29/0x2a` to dmengine.
  Real run PASS with all eight checks. Feeding those commands to dmengine
  alone still yields no HTTP request, so the mock-DM exchange remains open.
  3 new tests; 511 tests (75 skipped); doctor green after rebuilding the
  tools image.
- **2026-11-15 — P2-7 real FUMO HTTP exchange**: decoded dmengine's OEM
  receive jump table: command 0/1 (not 0x28/0x29/0x2a) is the session start.
  `dmengine-fumo-http` triggers code 0/field1=1, brings loopback up and
  captures a real `POST /dm/message` with 907-byte WBXML SyncML at the
  loopback mock endpoint. Real run PASS with six checks. The mock returns an
  empty 200, so update completion is not claimed. 4 new tests; 515 tests
  (75 skipped); doctor green.
- **2026-11-15 — WBXML SyncML response completes the session**: decoded the
  WBXML tag table (token = table value + 0x3f; END = 0x01). The mock now
  returns Status 200 for the Alert/Replace commands plus Final. The real
  engine parses all three statuses, finishes with `result=0x600a` and reports
  SCOMO session state 1/lastError 0 with no abort. Real run PASS with eight
  checks. No update operations or success claim. 515 tests (75 skipped);
  doctor green.
- **2026-11-15 — P2-7 FUMO auth gate characterized**: the mock can send a
  FUMO `Exec` command and serve a package GET, but the real engine rejects
  the unauthenticated server with status 407 for `SyncHdr` and `Exec` and
  aborts 0x6011 (FUMO 24593). The earlier `dmengine-fumo-auth-gate`
  scenario asserted that gate; it is superseded by `dmengine-fumo-download`
  once the server credential was recovered. Real run PASS with eleven checks; 3 new tests; 518 tests
  (75 skipped); doctor green.
- **2026-11-15 — server auth recovered, DD and DP download complete**: the
  digest is `base64(MD5(MD5("lab:lab-secret") + ":" + "00000000"))`; the
  nonce is `AAuthData` (`MDAwMDAwMDA=` -> ASCII `00000000`). A server `Cred`
  that mirrors the client's exact WBXML layout is accepted (`Server
  authentication (by client), 401`). The mock then serves an OMA Download
  Descriptor; OEM confirmation code 10 (`DMC_REQ_DL_OK`) lets the engine
  fetch a 184-byte object (132-byte DP body plus a 52-byte lab HMAC trailer)
  with component/update tables and a 16-byte payload. It logs
  `DL session complete` and advances FUMO state 30 -> 40. The DP remains a
  structural fixture (no signature or update payload), so no install or
  update-success claim. Added `harness/dp.py` and `launch.py check-dp` to
  build and validate the container; 17 new tests. Real run PASS with fourteen
  checks; 535 tests (75 skipped); doctor green.
- **2026-11-15 — FUMO update request reaches the engine**: after download the
  mock answers the DM report session with a FUMO `Update` Exec. The engine
  queues `./ManagedObjects/FUMO/Update`, then rejects the structural DP with
  `0x6011` / FUMO `24593` and never reaches a completed update state.
  `dmengine-fumo-update` asserts the request, rejection and no completion
  (negative). Real run PASS with seventeen checks; 3 new tests; 538 tests
  (75 skipped); doctor green.
- **2026-11-15 — combined FUMO DownloadAndUpdate reaches update handoff**:
  the captured tree has an empty `DownloadAndUpdate/PkgURL` leaf, so the lab
  probe now inserts the loopback URL there. The mock sends
  `Exec ./ManagedObjects/FUMO/DownloadAndUpdate`; the engine downloads the
  DD/DP, advances FUMO state 30 -> 40 -> 60 and sends event 77 with
  `/update//lab-fumo` to the OEM handler (`confirmUpdateCB response=0`).
  A lab OEM result command `20`/`200` then drives
  `VDMC_FUMO_updateReport result=[200]`, `triggerReportSession(200)`, state
  `90 -> 10` and a completed DM report session. The result is lab-supplied
  and the physical updater is not run, so no install/update-success is
  claimed. Real run PASS with twenty checks; 541 tests (75 skipped); doctor
  green.
- **2026-11-15 — FUMO update failure result**: the same combined flow reports
  lab result `500` through OEM command `20`. The engine accepts it, logs
  `VDMC_FUMO_updateReport result=[500]`, triggers the DM report session,
  returns to idle and never enters success state `90`. `dmengine-fumo-update-
  failure` asserts the failure report and absence of success (negative). Real
  run PASS with twenty-one checks; 3 new tests; 544 tests (75 skipped); doctor
  green.
- **2026-11-15 — FUMO invalid update result**: result `0` is rejected by
  `validateResultCode` and remapped to `UNDEFINED(409)`. The engine still
  reports through a DM session, transitions state `70 -> 10`, and never enters
  success state `90`. `dmengine-fumo-update-invalid-result` asserts the remap,
  failure report and absence of success (negative validation path). Real run
  PASS with twenty-two checks; 3 new tests; 550 tests (75 skipped); doctor
  green.
- **2026-11-15 — FUMO missing-object download**: the DD parses and the OEM
  confirmation is sent, but `/object.bin` returns 404. The engine retries,
  logs `DL session aborted, 0x6306` and FUMO result 407 / error 25350, and no
  successful object download occurs. `dmengine-fumo-download-missing` asserts
  the 404, abort code, FUMO error and absence of a downloaded object (negative).
  Real run PASS with fourteen checks; 3 new tests; 553 tests (75 skipped);
  doctor green.
- **2026-11-15 — DP update-payload fixture**: `harness/dp.py` now builds and
  validates update-table entries and payload bounds. The mock serves a
  132-byte DP with one 16-byte `LABUPDATE-DATA01` payload; a loopback test
  proves the C fixture is byte-identical to the Python builder. All FUMO
  scenarios still download it. 3 new tests; 547 tests (75 skipped); doctor
  green.
- **2026-11-15 — FUMO resume**: the mock serves a 64/184 partial object with
  `Accept-Ranges` and an ETag. The engine records offset 64 and retries with
  `Range: bytes=64-` / `If-Range`; the mock returns the remaining 120 bytes
  with 206 and the download completes (state 30 -> 40, notification posted).
  `dmengine-fumo-resume` asserts partial, Range request, completion and
  notification. Real run PASS with seven checks; 3 new tests; 570 tests
  (75 skipped); doctor green.
- **2026-11-15 — FUMO resume across restart**: phase 1 serves only the
  64/184 partial object and writes `dlresume.dat`; the engine is stopped.
  Phase 2 restarts it with a Range-capable mock and `dm_state=1`; the engine
  sends `Range: bytes=64-`, the mock returns the remaining 120 bytes with 206,
  and the restarted engine completes the session, logs `Set state, 50` and
  posts the install notification. The restarted engine truncates its log at
  startup, so phase-2 checks read the whole log. `dmengine-fumo-resume-restart`
  asserts the restart state, Range request, completion and notification. Real
  run PASS with ten checks; 3 new tests; 573 tests (75 skipped); doctor green.
- **2026-11-15 — FUMO resume without ETag**: the mock serves a 64/184 partial
  with `Accept-Ranges` but no ETag. The engine records offset 64, logs
  `eTag=<[null]>` / `isIgnoreMissingETag=0`, sends **no** Range request and
  re-downloads the full 184-byte object, which completes (state 40,
  notification posted). `dmengine-fumo-resume-noetag` asserts the recorded
  offset, the fallback full GET, completion and notification. This shows
  resume requires an ETag, not just `Accept-Ranges`. Real run PASS with eight
  checks; 3 new tests; 576 tests (75 skipped); doctor green.
- **2026-11-15 — DP multi-component/update fixture**: `build_dp_multi_package`
  serves a 291-byte object with two 28-byte component entries, three update
  entries and three 16-byte payloads (239-byte body plus the 52-byte trailer).
  The Python builder/parser and a loopback test validate the same layout
  byte-for-byte. `dmengine-fumo-download-multi` downloads it through the real
  DD/auth/object flow and asserts the two-component marker, notification and
  state 30 -> 40. Real run PASS with sixteen checks; 7 new tests; 583 tests
  (75 skipped); doctor green.
- **2026-11-15 — Multi-component combined DownloadAndUpdate**: the mock serves
  the 291-byte two-component/three-update object for an Exec on
  `DownloadAndUpdate`. The engine downloads it, advances state
  30 -> 40 -> 60, hands event 77 with `/update//lab-fumo` to the OEM handler
  and reports lab result 200 (state 90 -> idle). The result is lab-supplied and
  the package is structural; no physical install is claimed.
  `dmengine-fumo-download-update-multi` asserts the multi marker, combined
  command, handoff, result 200 and completion. Real run PASS with twenty-two
  checks; 3 new tests; 586 tests (75 skipped); doctor green.
- **2026-11-15 — Multi-component resume**: the mock serves a 64/291 partial
  of the two-component/three-update object with `Accept-Ranges` and ETag
  `lab-dp-291`. The engine sends `Range: bytes=64-` / `If-Range`, receives the
  remaining 227 bytes with 206, completes the DL session and advances state
  30 -> 40. `dmengine-fumo-resume-multi` asserts the offset/eTag, 206 request,
  completion and notification. Real run PASS with seven checks; 3 new tests;
  589 tests (75 skipped); doctor green.
- **2026-11-15 — Multi-component failure result**: the multi-component
  `DownloadAndUpdate` flow reports OEM result 500 after the event-77 handoff.
  The engine logs `VDMC_FUMO_updateReport result=[500]`,
  `triggerReportSession(500)`, reports through a DM session and returns to idle
  without state 90. `dmengine-fumo-download-update-multi-failure` asserts the
  multi marker, handoff, failure result and absence of success. Real run PASS
  with twenty-three checks; 3 new tests; 592 tests (75 skipped); doctor green.
- **2026-11-15 — Multi-component invalid result**: the 291-byte
  `DownloadAndUpdate` flow receives OEM result 0. `validateResultCode` remaps
  it to `UNDEFINED(409)`; the engine reports through a DM session, transitions
  state 70 -> 10 and never enters success state 90.
  `dmengine-fumo-download-update-multi-invalid-result` asserts the multi
  marker, remap, failure report and absence of success. Real run PASS with
  twenty-four checks; 3 new tests; 595 tests (75 skipped); doctor green.
- **2026-11-15 — FUMO bad-signature boundary**: the mock flips one bit in
  the lab HMAC trailer. The engine still downloads the 184-byte object, posts
  the install notification and advances to state 40. `check-dp --key` rejects
  the same object with a signature mismatch, proving the trailer is not
  engine-enforced. `dmengine-fumo-download-badsig` asserts the engine path and
  the mock marker (negative security boundary). Real run PASS with sixteen
  checks; 3 new tests; 567 tests (75 skipped); doctor green.
- **2026-11-15 — FUMO update without result**: the combined flow withholds
  the OEM result after event 77. The engine remains in update progressing
  (`Set state, 60`), never logs `VDMC_FUMO_updateReport`, never sets state 90
  and issues no success report. `dmengine-fumo-update-no-result` asserts the
  download/update handoff and the absence of completion. Real run PASS with
  nineteen checks; 3 new tests; 563 tests (75 skipped); doctor green.
- **2026-11-15 — FUMO notification failure**: the DP download succeeds but
  `/notify` returns HTTP 500. The engine retries, logs
  `DL session aborted, 0x6308` and FUMO result 503 / error 25352, and never
  reaches state 40/60. `dmengine-fumo-notify-failure` asserts the 500
  notification attempts, abort/FUMO error and absence of completion (negative).
  Real run PASS with fifteen checks; 3 new tests; 560 tests (75 skipped);
  doctor green.
- **2026-11-15 — FUMO install notification**: the mock handles
  `POST /notify`, logs `MOCK_DM_NOTIFY path=/notify bytes=11 body=900 Success`
  and returns 200. `dmengine-fumo-download` asserts `fumo-notify`; the combined
  scenario still passes with the same notification. Real download run PASS
  with fifteen checks; 557 tests (75 skipped); doctor green.
- **2026-11-15 — DP signature trailer**: `harness/dp.py` supports a lab
  HMAC-SHA256 trailer and `check-dp --key`; the mock serves a 184-byte object
  (132-byte body + 52-byte trailer). A loopback test verifies the C fixture
  against the Python builder, and tampering is rejected. This is an integrity
  fixture, not a vendor firmware signature. All FUMO scenarios still download
  it. 4 new tests; 557 tests (75 skipped); doctor green.
- **2026-11-15 — NAS import verified**: 9.4 GB preservation copy complete;
  all archives, partitions, runtime files and the navi2 archive match.
  `meta/SOURCE.txt` was finalized after the original manifest, so its one
  stale entry was corrected on the NAS with `SHA256SUMS.orig-20261115` and
  `MANIFEST-CORRECTION.txt`; the capture script now writes metadata first and
  hashes last, excluding `SHA256SUMS*`.
- **2026-11-24 — stock AppHomeScreen research**: vcan CAN fix removes the
  `__fdelt_chk` abort; Weston GL (`kms_swrast`) avoids the pixman 0×0 assertion;
  the IVI surface is created and a research `ivi_controller` helper adds it to
  a WM layer for capture. 32 missing theme PNGs are staged as placeholders;
  the 1920×720 QMP frame is the real app's home-screen QML, labelled
  placeholder. QMP clicks do reach the app's IVI surface (`wl_surface@16`,
  IVI surface `11000`); QML logged `PREVIEW_PRESSED`. The press coordinate was
  the defect: Qt's `pointer_enter` ignores the enter coordinates and uses the
  stored motion position, so the first press landed at `0,0`. A lab-only
  `libwlptr.so` `wl_pointer` listener shim fixes the press; the click then hits
  a real menu item (`MENU_ITEM_CLICKED id=18`,
  `MAIN_LIST_ITEMCLICKED_HANDLE(18)`) and the app requests
  `com.lge.hyundai.avn.appmanager`, which is absent (`ServiceUnknown`). The
  layer helper's `ivi_controller_surface.set_input_focus` is rejected
  (`invalid method 9`); that is the layer helper's interface, not the
  input-delivery path. Keys remain unverified.
  Launcher boot-info/FG, DB/SMACK menu-grid data, launcher-child QtQml crash
  and real car theme assets remain WIP.
- **Remaining:** P2-3 (recorder), P2-6 (hardware) and the now-feasible
  P2-7/P2-8/P2-9 slices using the car dump; P3 deferred; P0.5 S5–S10 open.
