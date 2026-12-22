# 37 — VM iteration playbook (agents)

Status: **operating instruction**. Scope: any Ioniq/Gen5W work that can be
bench-tested before the car. This is the front door; the deep references stay
in docs/14 (lab overview), docs/22 (build), docs/24 (stock-init VM) and
`tools/vm/RUNBOOK.md`.

Last recorded local state (2026-12-13): Mode V `boot` PASS on the vendor
kernel and through the `scourge` MCP. The authentic-UI bench is installed and
exercised here (car profile `UNECE=0`, stock Home frame, hardware keys and
batched input). The car read-only MCP lane is exercised (status, logs,
`scourge-pkg` read/audit, read/list/pull). A remote Bluelink wake gives SSH
with the panel dimmed or off, so a black `car_screenshot` there is expected,
not a fault. Car writes are implemented but not car-validated; the bench
controller install is a one-time owner step on a fresh clone.

The one rule that matters most: **route by the claim, not by the tool.** A VM
is not a smaller car and not every VM lane can support every claim.

## 0. One-minute route

| The claim is about… | Lane | First command |
|---|---|---|
| policy, Smack, update/install, boot chain, security | **A — Mode V**, vendor kernel | `cd tools/vm && python3 -B launch.py run --profile conformance --scenario boot` |
| package/runtime logic, D-Bus, recovery, update state | **A — Mode V** scenario | `python3 -B launch.py run --profile conformance --scenario <name>` |
| QML/UI, theme, touch behaviour in the real userland | **C — stock-init VM** | `sudo -n /usr/local/sbin/gen5w-vm-ctl start --unece 0 --profile car` |
| Weston/QML substrate only | **B — Mode C** | `python3 -B launch.py daemon start --kernel compat ...` |
| timing, GPU, radio, cameras, CarPlay, modem, keystore | **car only** | stop and plan a parked-car test |
| read car state, screenshot, logs, package status | **MCP car lane** | `scourge_status`, then `car_status` / `car_screenshot` |

If the `scourge` MCP is registered, call `scourge_status` first; otherwise use
the CLI. The MCP is a convenience layer, never the evidence of record.

## Release stop conditions

- A VM PASS, stock-init PASS, MCP result, `update-preflight` or `check-run`
  is evidence for that lane only — not car validation, recovery proof or
  owner manual acceptance.
- The Mode V `recovery-*` scenarios exercise lab fixtures; they do not
  establish car A/B/updater recovery.
- Only historical build 5 is car-validated; current-tree build 6 WIP
  (`config/messages.json`, 26 locales), V0.7, V0.3 and package-manager paths
  must not be presented as supported.
- Any real hash/pin/schema/test/host-key mismatch stops (verified `.ver`
  package-map warning excepted); no workaround. See
  [AGENTS.md](../AGENTS.md) “Release stop conditions” and
  [docs/03](03-stage1-build.md) for canonical status, manual acceptance and
  controlled-validation rules (controlled WIP validation stays allowed and
  stays WIP).

## 1. Truth labels

Every result carries one of these, and the label travels with the claim:

- **`VM-validated (Mode V, vendor kernel)`** — policy, Smack, update,
  boot-slice and security claims. Only Mode V.
- **`compat-validated (Mode C)`** — graphics/substrate, package install,
  QML runtime. Never policy or stock-UI evidence.
- **`authentic-UI (stock-init VM, mainline/llvmpipe)`** — userland behaviour,
  layout, rendering and touch in the firmware's own `esinit`/systemd/Weston
  stack. Never policy, boot-chain, GPU or hardware evidence.
- **`car-validated`** — only after the owner's parked car confirms it.
- **`WIP`** — anything else.

Never promote a result from a lower lane to a higher one. A green screenshot
is not a policy proof; a Mode V systemd slice is not a Home screen.

## 2. Preflight (do this before booting)

```sh
git status --short
git log --oneline -1
pgrep -af qemu-system-x86_64 || true       # one VM at a time
```

Mode V / C:

```sh
cd tools/vm
python3 -B launch.py doctor --graphics
ls -l bzImage rootfs.img tools.*.img 2>/dev/null
```

The images are gitignored and built from the owner's own firmware
(docs/22). A missing image is a setup task, not a reason to improvise.
`doctor` also validates every scenario/profile contract and the compat pin;
`doctor` and `check-run` validate the harness/scenarios, not a firmware
release, car recovery or manual parked-car acceptance.

Stock-init VM (bench):

```sh
ls -d ~/gen5w-vm-bench
test -x /usr/local/sbin/gen5w-vm-ctl && echo controller-ok
python3 ~/gen5w-vm-bench/tools/mcp_helper.py status
test -f ~/gen5w-vm-bench/config/profiles/car.conf && echo car-profile-ok
```

If the controller is missing, ask the owner to run
`~/gen5w-vm-bench/host/install-host.sh` once. It installs one narrow
`NOPASSWD` entry for `/usr/local/sbin/gen5w-vm-ctl`. Never hand-roll sudoers
or run the whole bench as root.

Car (read-only, through the configured SSH route; the owner default is the Pi
USB-SSH jumpbox):

```sh
ssh -p 2222 <pi-user>@<pi-host> 'hostname; ip -br addr show usb0; \
  cat /sys/class/udc/*/state; ip neigh show dev usb0; \
  timeout 2 bash -c "</dev/tcp/10.55.0.2/2224" && echo CAR_PORT_OPEN'
```

Expect `usb0` UP, UDC `configured`, neighbour `REACHABLE`, port open. The
head unit can take 30–60 s after boot; retry before declaring it down. On the
owner's Pi use its **port 2222 key-auth** path for automation, never its port
22 Tailscale identity-auth path. Other setups can connect directly or through
their own OpenSSH `-J` jump host (`SCOURGE_CAR_SSH_ROUTES`,
`SCOURGE_CAR_JUMP`; see `tools/mcp/README.md`); the `usb0`/UDC/ARP check is
specific to the Pi jumpbox route.

## 3. The eight-step loop

1. **Write the claim and the acceptance check before booting.** “The QML page
   renders and the tap closes it” is a check; “looks right” is not.
2. **Do the cheap static work first.** Grep the rootfs/QML, read the ELF,
   check the manifest. No boot is needed to answer many questions.
3. **Boot the smallest lane that can answer the claim.** Mode V for policy,
   bench for authentic UI, Mode C for substrate.
4. **Deploy through a supported channel.** Package installer, bench/daemon
   exec, bench `tools/push.sh`, or a prepared car write. Never edit the
   read-only rootfs.
5. **Observe from fresh state.** Logs first (`smack`, `dmesg`, `systemd`,
   `dlt`), screenshot/touch second. Do not trust a stale frame.
6. **Assert mechanically.** A scenario check, `check-run`, an explicit
   command exit, or a screenshot diff. Record the exact check.
7. **Iterate with state.** Checkpoints for the bench; `--state`/daemon for
   Mode C; one cold boot per hypothesis, not per keystroke.
8. **Record the result and the gaps.** Evidence path, lane, variant, commit,
   what passed, what was **not** tested.

Stop on a failed gate: hash/pin mismatch, unexpected bytes, schema-invalid
result, host-key mismatch, or a scenario that needs a workaround. Fix the
gate or report; do not tune the test until it passes.

## 4. Lane A — Mode V (policy truth)

```sh
cd tools/vm
python3 -B launch.py run --profile conformance --scenario boot
python3 -B launch.py run --profile conformance --scenario usb-discovery \
  --tools tools.<date>.img --usb update-k.img
python3 -B launch.py run --profile conformance --scenario vendor-esinit-spi \
  --rootfs work/vm/fidelity/rootfs.img \
  --root-partition /dev/mmcblk0p5 \
  --kernel-image work/vm/fidelity/bzImage --timeout 300
```

One-off command in the same substrate:

```sh
python3 -B launch.py run --kernel compat --cmd 'uname -a; id; cat /proc/partitions'
```

Result handling:

```sh
python3 -B launch.py show <run-id> --strict
python3 -B launch.py check-run <run-id>
python3 -B launch.py extract <run-id> qmp-screenshot.png /tmp/shot.png
```

What Mode V can establish: vendor-kernel boot slices, Smack/policy, D-Bus
contracts, package install/restore, update/DM/FUMO state machines, recovery
slices, Rust/Java runtime. What it cannot: a full stock Weston/Home boot
(WIP), display/input (Mode V is headless), GPU/radio/CAN timing, the
device-credential path.

Mode V is input-free by design. A scenario may produce a QMP/artifact
screenshot where a display/artifact path exists, but that is not a Home-screen
UI proof and never a touch result. Do not ask Mode V for interactive UI.

## 5. Lane B — Mode C (graphics substrate)

```sh
cd tools/vm
python3 -B launch.py daemon start --kernel compat --state states/daemon \
  --display vnc --vnc-display :7
python3 -B launch.py daemon status
python3 -B launch.py daemon exec --cmd 'uname -r; ls /media/host'
python3 -B launch.py daemon screenshot --output /tmp/daemon.png
python3 -B launch.py input --qmp runs/daemon/qmp.sock --click 640,360
python3 -B launch.py daemon stop
```

Use `ui-smoke` and the visual tools for the substrate:

```sh
python3 -B launch.py run --kernel compat --rootfs work/vm/usable/rootfs.img \
  --profile research --scenario ui-smoke --qmp-screenshot
python3 -B launch.py visual baseline <run-id> qmp-screenshot.png ui-smoke
python3 -B launch.py visual compare <run-id> qmp-screenshot.png ui-smoke
```

Mode C proves that the QML engine/Weston substrate works and gives fast
screenshots. It is **not** the stock Home stack and never policy evidence.
If the question is “does this look/behave like the car’s real UI?”, go to
Lane C.

## 6. Lane C — stock-init VM (authentic UI)

This lane boots the firmware’s own `esinit` → systemd → Weston → apps. It is
the only VM lane that can answer authentic UI/userland questions. It uses a
mainline kernel and software GL; it is **not** policy evidence.

### C1 — bench-managed (preferred)

One-time setup (owner-approved): clone the bench, seed it from the owner’s
built stock-init checkout, and install the host controller. The repo does not
vendor the bench or its firmware; the paths are local and gitignored.

If a built stock-init checkout already exists, seeding avoids a 15–20 minute
Docker/loop rebuild: symlink `firmware/{rootfs.tar.gz,new_gui,navi}`, symlink
the read-only `build/{bzImage,initramfs.gz,vmkit.img,emmc.img,navi-base.img,
mesa-kit,smack-relabel-ro.sh}`, copy `build/navi-stock.cow` (the bench needs
its own writable snapshot), rewrite `build/navi.base` to the bench path, and
extract `build/rootfs-ro` from `firmware/rootfs.tar.gz`. If the seeded boot
fails, fall back to the documented `make` in the bench checkout. Never run the
bench build with an un-reviewed `sudo docker`/loop-device wrapper.

```sh
cd ~/gen5w-vm-bench
sudo -n /usr/local/sbin/gen5w-vm-ctl start --unece 0 --profile car
python3 tools/mcp_helper.py status
tools/guest.sh 'id; uname -a; cat /etc/version.txt'
tools/shot.py /tmp/bench-home.png
tools/checkpoint.sh save clean_home
```

First boot may land in factory mode. If it shows “Switch to User Mode”, switch
it, choose language/Driver 1, confirm Home, then save `clean_home`.
Subsequent sessions:

```sh
sudo -n /usr/local/sbin/gen5w-vm-ctl start --unece 0 --profile car
tools/hwkey.sh home
tools/touch.py tap 900 360
tools/push.sh /rw_data/<dir> <local-file-or-dir>
tools/checkpoint.sh load clean_home
sudo -n /usr/local/sbin/gen5w-vm-ctl stop
```

Match the car’s variant: `UNECE=0`, `CAN_TYPE=2`, `PROFILE=car` only when
`config/profiles/car.conf` exists. Generate it from the owner’s dltlog:

```sh
cd ~/gen5w-vm-bench
python3 tools/carlog.py profile <dltlog-dir> --name car
```

`UNECE=1` is a different vehicle: enforcing Smack, LUKS `/rw_data`, no Wi-Fi
manager. It is useful for policy testing, but label it as a variant, not “the
car’s default”.

### C2 — manual fallback

The existing stock-init checkout can still be started by hand:

```sh
cd ~/ioniq5-gen5w_l-vm
HEADLESS=1 UNECE=0 CAN_TYPE=2 ./start.sh
```

Every control path there assumes root-owned sockets, so `sudo` is required;
`sudo -n` fails in an unattended agent shell. Use this lane only when the
owner is present or the bench controller is unavailable. Do not invent a
sudoers rule to work around it.

### Local asset map (owner-specific, local-only)

| Path | Role |
|---|---|
| `~/gen5w-vm-bench` | stock-init bench + host controller (agent UI lane) |
| `~/ioniq5-gen5w_l-vm` | built stock-init checkout; manual fallback, no license |
| `~/ioniq/vm/cloudpapi/` | prepare/capture/evidence scripts for the stock-init VM |
| `~/ioniq/vm/captures/` | local car asset pulls and probes (never committed) |
| `~/ioniq/evidence/mcp/` | MCP screenshots, pulls and audit (never committed) |

### Lane C rules
- **Push into `/rw_data`, `/tmp`, `/log_data` or `/run`**; never the read-only
  rootfs. `tools/push.sh` applies `chsmack -r -a _`; keep that behaviour.
- **QML:** after editing a `.qml` on `/rw_data`, restart the owning app once
  (`kill -TERM $(pidof AppHomeScreen)`); `AppLauncher` caps rapid restarts, so
  batch edits before restarting.
- **Never `cat /dev/kmsg`** (blocks `vmsh` until reboot) and never
  `LayerManagerControl get scene` (crashes Weston).
- **ABI:** x86-64 baseline, glibc ≤ 2.25, no AVX/AVX2. Check with
  `readelf`/`objdump` before deploying a binary.
- **The `vm_exec` guard is lexical.** It rejects the command string's obvious
  kmsg/LayerManagerControl forms, but a pushed script can contain anything.
  Treat the bench as disposable, not as a security sandbox.
- **Missing hardware is not a bug:** Wi-Fi/BT, modem/Bluelink, CarPlay iAP2,
  radio tuner and the keystore do not work here. Do not “fix” them in the VM
  and call it car-validated.

## 7. Lane D — the `scourge` MCP

The MCP is one stdio server with three namespaces:

| Namespace | Target | Use |
|---|---|---|
| `vm_*` | stock-init bench | start/stop, screenshot, tap/swipe/hwkey, exec, push/pull, logs, checkpoint |
| `scourge_*` | first-party `tools/vm` | `scourge_policy_doctor`, run a Mode V/C scenario, check a result, list runs |
| `car_*` | head unit via configured SSH route | status, screenshot, logs, read/list/pull, inventory (`confirm="CAR"`), `scourge-pkg` read-only, prepared writes |

Start with `scourge_status`, then `scourge_doctor`. The VM defaults are the
car variant (`unece=0`, `profile=car`). The car tools **do not commit state by
default**; manager status/list queries may initialize `/rw_data/scourge` and
`/run/scourge`, and a `pkg_apply` prepare writes the bundle to a private car
`/tmp` stage to compute the plan (the result lists it under `car_writes`).
State changes require `SCOURGE_CAR_MODE=apply` (or `recovery`) and the
two-step `car_prepare` → owner approval → `car_apply` token.

Car transport facts the MCP encodes:

- Owner default: desktop → Pi **2222** (key auth) → `usb0`
  **10.55.0.1/24** → car **10.55.0.2:2224** (`wifi1b`, UID 0). A direct
  connection or another jump host is configured via `SCOURGE_CAR_SSH_ROUTES`
  / `SCOURGE_CAR_JUMP`; ordered routes fail over on SSH connection errors for
  read-only calls, never for state-changing commands.
- no `scp`/sftp on the car: pulls use `ssh cat` / a `tar` stream.
- no `timeout` on the car: the SSH subprocess deadline is the guard.
- `scourge-pkg` is at `/app/share/scourge/bin/scourge-pkg`, not in `PATH`.
- `/rw_data` is often nearly full; `car_status` reports `disk_pressure` and
  prepared package writes refuse below the configured floor.
- the old SSH stack prints a post-quantum warning on stderr; it is expected.

Car writes that are **not** exposed: firmware update, raw partition writes,
`netpolicy --apply`, package remove/transfer/migrate/adopt/source-add,
reboot/poweroff. Those stay in the runbooks and require the owner. Path
checks run before execution, but a concurrent car-local root process can still
race a symlink; the MCP is not a security sandbox.

Setup and the full tool table live in `tools/mcp/README.md`. The local config
is `config/mcp.local.env` (gitignored); copy
`config/mcp.local.env.example` and fill it from your own SSH/known_hosts
settings. The owner default is the Pi jumpbox; direct and custom jump routes
are configured with `SCOURGE_CAR_SSH_ROUTES` / `SCOURGE_CAR_JUMP`. Do not
commit either the filled config or the evidence. During development the
OpenCode entry may point at a worktree; after merge, point it at the main
checkout and restart the agent session so the renamed/updated tools load.

## 8. Evidence standard

Every run leaves an evidence path, and the path is part of the report.

- **Mode V/C:** `tools/vm/runs/<run-id>/` with `result.json`, `serial.log`,
  screenshots and `failure/summary.md` on failure. `check-run` must pass.
- **Bench:** `run/` sockets/logs plus `tools/shot.py` output and checkpoints.
- **Car/MCP:** screenshots, pulls, inventory and app restarts write
  `~/ioniq/evidence/mcp/<UTC>-<target>-<tool>/` (0700/0600) with `meta.json`.
  Status/read/list/logs/exec/package reads return inline and are recorded in
  `~/ioniq/evidence/mcp/audit.jsonl` (tool name/result), not as per-call
  artifacts.
- **Never commit OEM firmware, screenshots, logs, profiles, checkpoints or
  VIN-adjacent data.** They are local-only and gitignored.

Report template:

```text
Lane:        Mode V | Mode C | stock-init | car-only | MCP car
Claim:
Variant:     UNECE=0/1, CAN_TYPE=2, profile=..., firmware=...
Commit:      <sha> (dirty: yes/no)
Evidence:    <run-id / evidence path>
Passed:      <exact checks>
Failed:      <exact failures / blockers>
Not tested:  <the rows this does not prove>
Verdict:     PASS / FAIL / BLOCKED / WIP
```

A VM PASS is not car-validated. If the car has not confirmed it, the result is
WIP, and the handoff says so.

## 9. Never-list

1. Never make a policy, boot-chain, encryption or hardware claim from Mode C
   or the stock-init VM.
2. Never edit the read-only rootfs; deploy to `/rw_data` or a package.
3. Never skip a hash/pin gate or “best-effort” a mismatched ELF.
4. Never `cat /dev/kmsg` on the VM/car; use `dmesg` or the harness logs.
5. Never run `LayerManagerControl get scene`.
6. Never push an unlabeled file under enforcing Smack; `chsmack -a _`.
7. Never run two VMs against the same run/state directory; use the lock.
8. Never use the owner Pi’s port 22 identity-auth path for automation; use
   2222 on that jumpbox.
9. Never delete `known_hosts` or disable host-key checking.
10. Never run a car write without the prepare/approve/apply sequence and a
    free-space check; unknown free space is a stop.
11. Never commit OEM/evidence data or a third-party checkout.
12. Never present a VM result as car-validated.

## 10. Troubleshooting

| Symptom | Action |
|---|---|
| `tools ... unmanifested/stale` | rebuild with `sh tools/vm/build_tools.sh tools.<date>.img`; update `--tools` |
| compat pin mismatch / missing initramfs | `sh tools/vm/compat/pin-kernel.sh && sh tools/vm/compat/build-initramfs.sh` |
| `no_running_vm` | stop the listed `vm-lab` QEMU PID; do not kill another run dir |
| blank QMP frame | attach a display device; Mode C uses `virtio-vga` |
| `QML` change has no effect | restart the owning app once; batch edits; check the QML log |
| Smack denials after push | `chsmack -r -a _ <dir>`; verify with `vm_logs(source="smack")` |
| factory-mode screen | switch to User Mode, choose language/Driver 1, save `clean_home` |
| black navigation frame | missing `/navi` map set or `MAP_SHARE=0`; not a UI bug |
| `sudo: a password is required` | stop; ask the owner to run the controller install or start the unit; never hand-roll sudoers |
| `profile car` not found | `carlog.py profile <dltlog-dir> --name car`, or pass `--profile ""` |
| UNECE mismatch | the owner’s car is 0; 1 is a different variant (enforcing/LUKS) |
| configured car route unreachable | check the configured direct/jump path; on the owner Pi route run `tailscale status`, then `ssh -p 2222 <pi> hostname`; the reverse-tunnel fallback is not independent |
| car port closed | on the Pi route check `usb0`, UDC `configured`, ARP `REACHABLE`, port 2224; wait 30–60 s |
| car host-key mismatch | stop; verify the SHA256 for `SCOURGE_CAR_HOST:SCOURGE_CAR_PORT`; never delete known_hosts |
| car screenshot is black | the unit may be asleep, dimmed or still booting; ask the owner to wake it and retry `car_screenshot(wait=60)` |
| `scp` fails on the car | no sftp-server; use `ssh cat` or a tar stream |
| `/rw_data` full | `car_status` pressure; free space before package writes; do not auto-delete |
| `scourge-pkg` “missing” | use `/app/share/scourge/bin/scourge-pkg`; it is not in `PATH` |
| MCP car tool times out | check `scourge_status`/`car_status`; the Pi or car is down; do not retry writes blindly |

## 11. Handoff / definition of done

- The claim, lane, variant and commit are recorded.
- The acceptance check is mechanical and passed (or the failure is exact).
- Evidence path exists and is local-only.
- `check-run` passes for Mode V/C results.
- The “not tested” list names the rows this does not prove.
- No gate was bypassed; no secret/OEM data entered git.
- For a car change: the owner's manual parked-car acceptance for the exact
  artifact is recorded, or the result stays WIP.
- If a commit was made without a human reading the diff: one independent
  DeepSeek V4.1 Flash-Max review with a `Second-Opinion:` trailer (rule 11).

## 12. Pointers

- docs/14 — VM lab overview, capabilities and limits.
- docs/22 — build fidelity/usable workspaces from the owner’s firmware.
- docs/23 — car asset capture (read-only inventory / USB dump).
- docs/24 — external stock-init VM and its exact differences.
- docs/25 / docs/26 — package platform and UI contribution contract.
- docs/38-installation-and-migration.md — package installation and migration.
- docs/39-altui.md — experimental AltUI guide.
- `packages/hudnav/docs/STATUS.md`, `packages/projection/docs/STATUS.md` —
  HUD Nav / Projection+ WIP status (one AU 260319 car only).
- `tools/vm/RUNBOOK.md` — the command reference for Mode V/C.
- `tools/mcp/README.md` — MCP setup, tool table and car safety.
- `config/mcp.local.env.example` — local MCP configuration template.
