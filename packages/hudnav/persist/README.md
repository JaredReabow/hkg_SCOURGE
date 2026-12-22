# Persistent Android Auto -> HUD (reference / WIP; installed on the contributor's car 2026-11-26 11:55 UTC)

This is reference code, not a supported installer (see ../README.md, "Lane"). `install-persist.sh --yes`
installs units only: it does **not** create `/rw_data/hudnav/enabled` (CAN transmission) and the
settings-store guard is opt-in (`HUDNAV_STOREGUARD=1`, see `../storeguard/README.md`). Enable
transmission yourself after a soak: `touch /rw_data/hudnav/enabled`.

Status: car-validated for one full reboot with the earlier (v2) boot guard ("boot confirmed", HUD arrow + distance working) and
one earlier session-mode drive. Roundabouts / slight / sharp / ramps not yet confirmed.

## Pieces
| Unit (`/etc/systemd/system`) | Script | Role |
|---|---|---|
| `hudnav-storeguard.service` (opt-in, not installed by default) | `/rw_data/hudnav-storeguard/hudnav-storeguard.sh check` | before pas-daemon: restore the shared settings index from the saved good copy if missing/damaged (the 2026-11-26 incident) |
| `hudnav-bootguard.service` | `/rw_data/hudnav-bootguard/hudnav-bootguard.sh early` | count genuinely failed UI boots (v3; host-tested only); two in a row -> rollback (kit renamed, preload/launcher/carplay reverted) |
| `hudnav-bootok.service` | same script, `ok` | confirm a UI boot healthy (pids stable, no crashes, index ok); background wakes not counted |
| `hudnav-premount.service` (new) | `/rw_data/hudnav/bin/hudnav-premount.sh` | oneshot, `After=local-fs.target`, `Before=carplay_iAP2.service ApplicationLauncher.service hudnav-aa.service`: verify stock hashes + kit checksums, bind-mount the DT_NEEDED copies, create the CP library gate, restart nothing; fail closed (REFUSE -> stock boot) |
| `hudnav-aa.service` | `/rw_data/hudnav/bin/hudnav-aa-boot.sh start` | start hudnavd (tx) after the session bus exists; detect the premount overlays and never restart the vendor services |

Kit: `/rw_data/hudnav/bin` (SHA256SUMS covers AppProjection.aa, aa_shim.so, hudnavd, hudnav-run.sh,
micom-send, micom-send-tp, CANService, aa-session.sh, hudnav-aa-boot.sh; SHA256SUMS.cp covers
iAP2Service-2.0.cp and cp_rg.so). The installer expects you to copy `hudnav-premount.sh` and
`hudnav-premount.service` into that folder before running install-persist.sh.
Switches: `/rw_data/hudnav/enabled` (master), `/rw_data/hudnav/aa-nav-enable` (AA overlay),
`/rw_data/hudnav/cp-enabled` (CarPlay overlay). `/rw_data/hudnav/cp-focus-enable` (WIP; car-tested on one AU 260319 car, 2026-11-30: boot and replug): CarPlay takes the
screen whenever the phone connects; it lives in aa_shim.so, so it also mounts the AppProjection copy. `/rw_data/hudnav/cp-rg-enable` is the CP library
gate created by the premount unit and removed by uninstall-persist.sh.

## Install / undo (legacy reference route — deprecated for new installs)

See `docs/38-installation-and-migration.md` for the manager-first
installation/migration flow. This persistent kit is reference/WIP and its
legacy USB/SSH install route is retained only for the contributor's car,
existing installs and rollback. `uninstall-persist.sh`, the recovery stick and
the boot guard remain the rollback path.

- Install: `sh install-persist.sh` (report) then `--yes`, from the kit folder. Tests: `tests/test_persist.sh`.
- Disable without removing: `rm /rw_data/hudnav/enabled` (next boot is stock).
- Remove: `sh /rw_data/hudnav/bin/uninstall-persist.sh --yes`.
- No SSH: the v4 USB recovery stick renames the kit (feature off next boot); the boot guard does the same
  by itself after two failed UI boots.

## Boot restart fix (2026-11-28, offline + host-tested; CAR UNVERIFIED)
Previously the overlays were installed by `aa-session.sh start --yes` / `cp-session.sh start --yes`
~10-12 s into boot, restarting AppProjection and carplay_iAP2.service. A phone already plugged in at
boot was claimed by the original service and the restarted one never saw it (AA also hit "not available
on user agreement screen"). Now `hudnav-premount.service` does the mounts before the vendor services
start; the boot script only starts hudnavd and verifies the mounts. Manual `aa-session.sh` /
`cp-session.sh` start/stop are unchanged for interactive use (they refuse `start` while premount's
bind mount is active, which is expected: use `stop --yes` first to switch back to a session overlay).
Car-tested on the contributor's AU 260319 car (2026-11-28): premount active at 4.3 s, before
carplay_iAP2.service (4.5 s) and ApplicationLauncher.service (4.5 s); both shims mapped in the first
process; iPhone and Android phone left plugged in through a reboot connected without a replug. The
old restart path also caused an intermittent "CarPlay never connects" (AppProjection kept a dead
iAP2 socket, ENOTSOCK in iAp2AppCarplayOnOff); premount removes that race.

Boot cost: premount is on the HMI critical path, and hashing the kit plus both stock targets took
~2 s from a cold eMMC. After one full verification it now writes `premount.stamp` (size, mtime,
ctime, inode and device of every file listed in SHA256SUMS / SHA256SUMS.cp, both SHA256SUMS files
and both stock targets, plus the pins). An identical stamp on a later boot skips the sha256 work;
anything else (no stamp, any stat-visible change, no `stat`) runs the full check. Like the full
check, the stamp does not cover the premount script and unit themselves. A kit content change that
keeps every stat field identical is only caught by the late re-hash below; the two stock targets
are not re-hashed later, so on fast boots they rely on the stat stamp alone. `hudnav-aa-boot.sh` re-hashes the kit after the UI is up and deletes
the stamp on a mismatch, so the next boot runs the full check and refuses. install/uninstall remove
the stamp. The script also starts as few processes as possible (one `stat` per listing, one `chsmack` read per
overlay, log written once at exit or on SIGTERM/SIGINT). Car-measured on AU 260319 (2026-11-29): premount 2.49 s -> 1.45 s,
ApplicationLauncher start 3.52 s -> 2.94 s, AppHomeScreen 9.39 s -> 7.98 s (single boots each).
