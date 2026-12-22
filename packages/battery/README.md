# Battery app — Ioniq 5 Gen5W (260128)

A **Battery** tile on the page-2 home-screen app grid, a full-screen Battery
overlay, and a small daemon that starts/stops battery preconditioning and opens
or closes the charge door.

It follows the verified `sideload_app_poc` harness: a QML-only UI change
deployed from an `initial_root` USB stick, with backup and restore. The daemon
is a static x86-64 binary in `/rw_data/battery/`; nothing is flashed and the
updater, bootloader and partitions are untouched.

**Status: WIP. The only car-validated battery behaviour is the 2026-12-08
preheat run in READY/gear 5 (0x2AD 0x10, 18→21 °C); Park and the opt-in
cluster countdown were not car-validated. Battery 1.0.2 (compact curve logs,
models and main-card charts) is offline/VM-validated only and was not
deployed to the car; there is no 1.0.2 car-validation claim. Battery 2.0.0
consumes `power-telemetry` and was deployed as a WIP package to the owner's
car on 2026-12-16 with basic live status/feed smoke checks only; formal
on-car validation and sign-off remain pending. Later Start/health
fresh-telemetry gating (2026-12-22) is vcan/host/package-test validated only.
The legacy USB install route is deprecated for new installs; see
`docs/38-installation-and-migration.md` and retain its restore script for
existing installs.**

The page surfaces the degraded telemetry state in the preheat band when required
feed telemetry is unhealthy (`feed_missing`, `feed_stale` or `invalid`),
disables Start and keeps Stop available. `/status` reports `ok:false`,
`telemetry_reason` and `blocked_reason` in that state (see `SPEC.md` §5.2 and
`docs/35-power-telemetry.md`).

## What it shows

The main page is one preheat-decision dashboard: a 64 px app bar, a full-width
preheat band (state, warm-up ETA, Start/Stop, and a pack-temperature panel
with the 21 °C target), then a DC panel and a pack panel.  The same structure
narrows from 1920 to 1280; there is no separate narrow layout.  Text and accent
roles follow `HomeThemeHelper` and the surfaces follow the day/night theme, so
the page is legible in both modes.

- The preheat band shows the **raw preheat curve** (battery temperature over
  elapsed time, with the 21 °C target line and the current temperature) on the
  main card whenever a current or last session exists; before the first
  session it keeps the static temperature runway.  The caption names the
  session and the live battery-care kW while heating.
- While charging, the DC panel switches to the **live charge session**: current
  kW, energy added, peak kW, SoC range, elapsed time, and a power-vs-SoC curve
  on the main card.  When idle it keeps the learned DC charge model chart.

- Minimum battery cell temperature from I-CAN `0x2FC`
- Exterior temperature and state of charge
- Battery heater state (Off / Preparing / Active / Requested) and battery-care
  instantaneous power (kW)
- A DC charge chart at the current state of charge: the text-coloured **X** is
  the predicted power at the current pack temperature, the success-green
  **ring** is the prediction at 21 °C for the same SoC.  The curve is built
  on-device from the owner's own DC sessions; it shows "learning" until two
  sessions support a cell and labels a nearest-cell fallback as low confidence.
- A **Start preheat / Stop preheat** button with the warm-up ETA to 21 °C
  (model first, live 2 °C span as fallback) in the preheat band.  The model ETA
  is shown even before preheat starts, labelled **If started now**; while the
  heater runs the same line carries the live battery-care power.  The live
  2 °C rate is cleared when a session ends.
- An **Open/Close charge door** toggle.  The page adds no Park/gear gate; the
  daemon vetoes only an observed charging cable, and the VCU is the authority
  while driving.
- A **Details** sheet with the notices list, the Daemon/Install service log,
  the **Show preheat countdown** toggle (off by default to avoid destination
  flicker), the **Export drive statistics** button, the **Save diagnostic
  logs** button and the debug footer.  Stats export and diagnostic logs are
  separate.
- Advisory notes for SoC < 20 %, utility mode, start timeout, and
  vehicle-initiated stop: the app bar shows the count and the Details sheet
  lists them; the blocking reason stays inline in the preheat band.  Preheat is
  blocked when the minimum battery temperature is above 21 °C.
- The manifest tile carries `allow_driving: true` and the page declares
  `drivingPolicy: "allow"`; the platform adapter opens it in motion with no
  dialog or per-open acknowledgement. The page property is honoured only with
  the manifest opt-in, and the package itself adds no lockout.
- All controls stay available while the car is in motion; Start still requires
  READY because the BMS refuses preconditioning otherwise.

## Bus split and feed dependency (Battery 2.0.0)

Battery 2.0.0 no longer opens CAN sockets.  The companion package
`power-telemetry` provides `power-telemetryd`, which is the single reader for
I-CAN/M-CAN/GPS and publishes the fixed feed at
`/run/power-telemetry/feed.sock` (and loopback HTTP `:8098`).  `battery_daemon`
subscribes to that feed and declares the capability requirement
`scourge.power-telemetry@1`; install `power-telemetry` first.  The battery app
still owns its control daemon, HomeScreen UI, statistics and curve logs.

| Data | Bus | Path |
|---|---|---|
| Battery temp, SoC, charge cable | I-CAN | `power-telemetryd` reads `0x2FC`, `0x326`; battery consumes feed |
| Outside temperature | I-CAN | `power-telemetryd` reads `0x226` byte 3; battery consumes feed |
| DC charge power | can1 | `power-telemetryd` reads `0x30E` byte 6 (cached fallback); battery consumes feed |
| Gear / Park, READY, precondition | M-CAN | cached frames via `power-telemetryd`; QML also reads factory models |
| Battery-care instant power (`pwrInstantHeat` + `pwrInstantBattery`, W) | QML | `AppPHEVModel`, echoed to battery `POST /env` every 10 s |
| Preheat, dash, charge-door commands | M-CAN | battery's micom D-Bus `SetCANMicomRecv` helper |

`power-telemetryd` has no file logger or status file; see
`docs/35-power-telemetry.md`.  The managed lanes are the `power-telemetry` +
`battery` packages (dependency enforced by the manager).  Battery 2.0.0 gates
Start and `/status ok` on fresh feed telemetry: `feed_missing` (no record or
dropped socket), `feed_stale` (record older than 30 s) and `invalid` (min-cell
temperature missing/stale beyond 15 s). Stop stays available while degraded;
the page surfaces the degraded state and blocks preheat Start (never Stop).
`run_stuff.sh` refuses a manager-owned unit. The legacy Battery USB payload
also builds and stages both daemons and enables/restarts
`power-telemetryd.service` before `battery-daemon.service`; that combined
installer path is WIP until car-validated and the route is deprecated for new
installs (`docs/38-installation-and-migration.md`). `run_stuff_restore.sh`
removes the legacy `power-telemetryd.service` only when its ExecStart names
`/rw_data/battery/power-telemetryd`, so a managed package unit is left alone;
it reports `services=FAIL` rather than masking a disable/removal/reload
failure and preserves manager-owned units as a reported conflict.

## Layout

```
src/battery_daemon.c        feed consumer + micom TX/state machine + HTTP/JSON API
src/battery_stats.c         compact stats store, journal, on-device models
src/battery_stats.h
src/Makefile                static build
artifacts/qml/...           BatteryPage.qml, BatteryTile.qml,
                            BatterySwitch.qml, QHMI_HomeScreenMain_Advanced.qml
artifacts/assets/battery/   battery_icon_n.png, battery_icon_d.png
artifacts/systemd/          battery-daemon.service (legacy USB root)
backup/...                  original 260128 Advanced QML (hash reference)
scripts/run_stuff.sh        installer
scripts/run_stuff_restore.sh
scripts/run_stuff_diag.sh
scripts/build_payload.sh
scripts/patch_advanced.py   regenerates both Advanced variants
scripts/make_icons.py
tests/test_daemon.py        vcan bench test
tests/test_stats.c          host stats/model test source
tests/test_stats_model.py   compiles and runs the stats/model test
tests/test_qt_preheat.py    offscreen QML regression test
tests/test_installer.sh     offline install/restore/Hello-coexistence test
```

## UI placement

The Battery app is **not** a swipe page. `patch_advanced.py` adds:

1. `BatteryTile` to the app grid. It uses the shared global allocator
   (`firstEmptySlot`) and takes the next custom-tile slot after Hello, WiFi
   and/or Tweaks. The tile can therefore land on page 2 or page 3 when page
   1 is full; it is not hard-coded to page 2.
2. `BatteryPage` as a full-screen overlay at `z: 2000`, opened with
   `open()`/`close()` and gated on `AppHomeModel.isAtOtherApp` so it never
   shows while another app owns the foreground. Input is disabled while a
   system popup is showing (`sysPopupShowing`).

The overlay starts at `y: 90` and is 630 px high, so it does not draw under
the clock/status bar. Tile coordinates stay relative to `menuPageN`, which is
already below the top menu bar. See `../wifi_app/docs/UI-TILES.md` for the
general rule.

## Build

```sh
make -C src
python3 scripts/make_icons.py
python3 scripts/patch_advanced.py \
    backup/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml \
    artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml
python3 scripts/patch_advanced.py \
    backup/hello/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml \
    artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello.qml
sh scripts/build_payload.sh /tmp/battery_usb
```

## Install (legacy USB route — deprecated for new installs)

Use `docs/38-installation-and-migration.md` for the manager-first
installation/migration flow. This legacy `run_stuff.sh` route is retained for
existing build-5/historical installs and rollback; do not create a new car
install with it. It refuses manager-owned units and fails closed on missing or
stale payload-matched daemons, systemctl failures or a failed UI relaunch.

Copy `run_stuff.sh`, `payload/`, `backup/`, `backup_current/`, `manifest.md5`
and `README.txt` to the root of a FAT/exFAT stick and plug it into the head
unit. The failsafe runs the script as root within ~8 s.

The installer:

1. Verifies `manifest.md5`.
2. Detects the stock QML, Hello, WiFi, Hello+WiFi, or a previous Battery
   install, and picks the matching Advanced variant. This lets Battery be
   installed before or after WiFi without deleting the other app's tile.
3. Backs up the current Advanced QML to `/rw_data/battery/backup/<stamp>/`
   and to the USB `backup_current/`.
4. Installs the QML, icons, both daemons (`battery_daemon` and
   `power-telemetryd`) and their systemd units. On a reinstall, a failed
   QML copy is retried after unlinking the destination (and remounting `/`
   rw if it went ro); the original `cp` error is kept in the install log.
   Both daemons and the `CANService`/`dbus-monitor` helpers are stamped with
   the installer's own SMACK label (`_` in the normal USB flow). The install
   fails if the `SMACK64EXEC` readback does not match, and reports the live
   daemon label as `daemon_smack` in `run_stuff_result.txt`.  `CANService` is
   the micom sender; the vendor service only accepts CAN sends from that
   process name.  See `docs/MICOM_WHITELIST.md`.
5. Enables and starts `power-telemetryd.service`, then
   `battery-daemon.service` (the battery daemon consumes the feed socket).
6. Restarts `AppHomeScreen` through AppLauncher app ID 11 and requires a fresh
   running payload-matched daemon for both services plus a successful UI
   relaunch; systemctl/UI failures set `status=FAIL`. It refuses to clobber a
   manager-owned unit that references `/app/share/scourge/packages/`.

Restore: copy `run_stuff_restore.sh` over `run_stuff.sh` and plug the stick in.
It restores the pre-install QML (including a Hello-patched file) and removes
the legacy daemons, tile and services (leaving a managed power-telemetry unit
intact). Service disable/removal/reload failures propagate as `services=FAIL`;
a preserved manager-owned unit is reported as `status=CONFLICT` (not silently
removed), and a failed UI relaunch sets `status=FAIL`.

## Daemon API

Bound to `127.0.0.1:8088` only.

| Method | Path | Meaning |
|---|---|---|
| GET | `/status` | full JSON state (includes a nested `stats` object) |
| GET | `/health` | liveness |
| GET | `/model` | charge curve at the current SoC + the X/ring predictions and ETA |
| GET | `/stats` | compact statistics/model state only |
| POST | `/env?ambient_c=C&heat_w=W` | QML heartbeat for exterior temp and battery-care watts (stale after 30 s) |
| GET | `/logs?source=daemon\|install\|restore` | last 16 KB of the selected log |
| POST | `/logs/dump` | queue a diagnostic log bundle to the USB stick |
| POST | `/stats/export` | queue a background stats/model export to the USB stick |
| POST | `/start` | start preconditioning (micom `0x0C7`) |
| POST | `/stop` | stop preconditioning (micom `0x0C7`) |
| POST | `/dash/on` | enable the `0x4E8`/`0x4CC` cluster display test |
| POST | `/dash/off` | disable the cluster display test |
| POST | `/chargedoor/open` | open the charge door (micom `0x4A2`) |
| POST | `/chargedoor/close` | close the charge door (micom `0x4A2`) |
| POST | `/chargedoor/toggle` | toggle the charge door |

The charge-door endpoints still accept a legacy `?park=1` query but ignore it.
Gear/Park is not a gate at the moment because `0x036` is unreliable; only an
observed charging cable vetoes the command.  The QML does not add its own
Park/cable gate and follows the daemon's `door_allowed` flag.

The daemon also mirrors `/status` to `/rw_data/battery/status.json` at startup,
on stable state transitions (including freshness expiry) and a 5-minute
heartbeat, without `fsync`; the QML page falls back to that file if HTTP is
unavailable. `/status` includes
`smack`, `smack_expected`, `smack_ok`, `smack_send`, `smack_monitor`,
`micom_name`, `micom_path`, `batt_b2`, `batt_b4`, `batt_age_ms`,
`precond_age_ms`, `batt_cond_age_ms`, `cable_age_ms`, `gear_age_ms` and
`temp_byte` so the privileged daemon, its helpers and the temperature source
can be verified without a shell.

### Statistics, curve logs and on-device models

Model state is local under `/rw_data/battery/stats/` (override with
`--stats-dir`). Raw curve logs live on the logging partition under
`/log_data/scourge/battery/` (override with `--curve-dir`); they never write
into `/rw_data`. No VIN, GPS, charger location or free text is stored.

- **Raw preheat/charge curves:** a 5 s in-memory sample drives a compact
  append-only binary log per session (`.sbc`). A record is written only when a
  meaningful value changes (temperature, ambient, battery-care watts, SoC,
  charge kW, state flags) or an event occurs; time gaps are carried by the
  next record's varint delta, so an unchanged hold costs zero bytes. Records
  have a per-session header, delta records/events, and a footer with duration,
  start/end temperature and SoC, energy, peak power, end reason and checksum.
  Writes are buffered and flushed in chunks when dirty (60 s max, session end
  or event), with `fsync` only at session end; files are never rewritten.
  Rotation keeps the newest 10 sessions per kind and caps the tree at 4 MiB.
  `tools/battery/decode_curve_log.py FILE --summary|--json` decodes them.
  The feature adds **no new CAN reads**: it uses the existing `0x2FC`/`0x2AD`/
  `0x30E`/`0x326`/`0x036`/`0x3AA` decode and the existing `/env` ambient +
  battery-care kW feed. Dedicated ambient/heater CAN decoding is deferred to
  the next minor version.
- **Live curves in `/model`:** the daemon keeps the current/last preheat and
  charge points in memory and exposes decimated `preheat_curve` and
  `charge_live_curve` objects (`points`, `active`, `available`, `complete`,
  `elapsed_s`, start/end temperature/SoC, `energy_wh`, peak power). After a
  restart the newest preheat/charge session is decoded back from the log for
  the card; `status` reports `curve_state` (`ok`/`error`/`disabled`).

- **DC charge model:** sparse 1 °C x 5 % SoC cells, each a 5 kW power
  histogram.  Samples are taken at most every 10 s while `0x326` reports
  charging and `0x30E` reports a valid kW value, with fresh and in-range
  temperature/SoC (-20..40 °C, 0..100 %); out-of-range CAN is rejected, not
  clamped.  A session is recorded only when its peak is at least 30 kW, so AC
  sessions do not enter the DC curve.  A cell is used only after samples from
  **two distinct sessions**; otherwise the page labels a nearest supported
  cell within two bins as low confidence.  There is no extrapolation.
- **Preheat model:** 1 °C buckets from -20 °C to 21 °C, split by ambient bands
  and aggregated across bands.  Battery-care watts are trusted only while
  preheat is active and the pack is at or below 21 °C; tracking stops above
  21 °C.  The ETA integrates the bucket means, with the live 2 °C span as the
  fallback while the BMS reports an active warm-up; the 5 °C span is
  validation/trend only and never drives the ETA.  The live rate is cleared
  when the session ends, and the model ETA remains visible when preheat is off
  as **If started now**.
- **Chart snapshot:** the curve, SoC and both markers come from one `/model`
  response; if it is unavailable the whole snapshot clears instead of mixing
  in fresh `/status` markers.  Each marker shows its own source and sample
  count.
- **Storage:** completed sessions append a compact binary record to
  `charge.journal`; the journal is folded into `charge_agg.bin` at 512 KiB or
  shutdown.  Each session has a durable sequence, and the aggregate stores the
  last/next sequence so a crash cannot count one session twice.  Journal and
  in-progress records (including cell keys) are validated into a temporary
  cell array before they are merged; a torn tail is truncated.  A restart
  during one physical charge resumes the checkpoint and counts it once when it
  ends.  `preheat_agg.bin` is rewritten atomically at session end.  Model TSVs
  and metadata are regenerated at startup and after each session (the 5-minute
  charge checkpoint only updates `charge.inprogress`, not the model files).
- **Status mirror wear:** the HTTP `/status` endpoint is the live source. The
  on-disk `status.json` mirror is written only at startup, on stable state
  transitions and a 5-minute heartbeat, without `fsync`; the old 1 Hz
  fsync+rename loop is gone.
- **Feed:** the QML sends ambient/battery-care watts every 10 s.  The
  heartbeat keeps running while preheat is active even if the overlay is
  hidden by Home or another app; the daemon treats the feed as stale after
  30 s.  Charge samples require fresh temperature/SoC and charging state, so a
  CAN dropout cannot train a bogus cell. Curve logs record validity flags and
  hold the last value across a transient dropout instead of plotting a false
  dip.
- **Export:** **Details → Export drive statistics** queues a background child
  that writes a timestamped `battery_stats_<UTC>/` directory to the USB stick,
  including the `preheat/` and `charge/` `.sbc` logs. The HTTP loop stays
  responsive; `/status` reports `stats_export_state`/`_message`/`_dir`. Each
  required model file and the README must be written, and a no-USB failure
  stays visible in the status. Diagnostic log dumps also copy the curve logs.
  This is separate from **Save diagnostic logs**.

### Details sheet and USB log dumps

The main page has no console.  **Details** opens a modal sheet with the
Daemon/Install live log (last 40 lines, 2 s refresh), the countdown toggle,
the stats export button, the diagnostic log button and the debug footer.

`battery_daemon --dump-logs [--usb DIR] [--reason TEXT]` writes
`battery_logs_<UTC>/` to the stick with the daemon/install/restore logs, the
last status, `smack_expected`, and a `state.txt` snapshot (mounts, process and
SMACK state, CAN interface, QML hashes, journal, dmesg, and a 2 s CAN sniff).
The daemon does the same in a forked child for `POST /logs/dump`.
Only the newest 5 bundles are kept.  The stick is found via `/proc/mounts`
under `/media/*` or `/run/media/*` with no filesystem-type whitelist (the car
uses Tuxera `texfat`), and is remounted rw first.

Error dumps are automatic on micom/preheat/charge-door send failures, at most
**once per 10 minutes** (the timestamp persists across daemon restarts).
Manual dumps are unlimited.  `/status` reports `dump_state`, `dump_message`
and `dump_dir`.

## Commands

All M-CAN commands go through the factory micom service:

```
dbus-send --system --type=method_call --dest=com.lge.car.micom /Can \
  com.lge.car.micom.can.SetCANMicomRecv \
  array:byte:0x00,0xc7,0x08,0x00,0x00,0x00,0x40,0x03,0x00,0x00,0x00
```

- Preheat mode enable (only when `0x25D` says conditioning is off):
  `0x0C7` `00 00 00 F0 07 00 00 00` ×3, then `E0 07` ×3.
- Preheat start: `0x0C7` `00 00 00 40 03 00 00 00` ×3, then `E0 07` ×3.
- Preheat stop: `0x0C7` all zero ×3, then `E0 07` ×3.
- Preheat nav override: `0x4ED` `00 00 00 00 00 10 A0 00` at 5 Hz while a
  request is active.  The separate cluster-display test sends `0x4E8`+`0x4CC`.
- Charge door, factory frames: open = `0x4A2` all-FF then `0x4A2` with `DF`
  in data[3]; close = `0x4A2` all-FF then `0x4A2` with `EF` in data[3]
  (from the decompiled TmsRemoteApp `EVRemoteChargeDoorOpen/Close`).
  `0x4C5` is not a door command; it belongs to the target-SoC path.
  An unknown cable state (no `0x326` on the bus) is advisory and no longer
  blocks the door.
- In the package lane (1.0.1+), all micom frames are sent through
  `/app/share/scourge/packages/battery/bin/micom-send`, a wrapper around the
  package-owned vendor copy at
  `/app/share/scourge/packages/battery/bin/CANService`. The legacy installer
  keeps its `/rw_data/battery/bin/` pair.  The vendor micom only accepts CAN sends
  from a short list of process names; `dbus-send` is not on it.  See
  `docs/MICOM_WHITELIST.md`.  The wrapper also has a
  `fixed <idhi> <idlo> <start> <size> <data>` mode for
  `SetCANFixedMicomRecv`, used by Tweaks for the cluster blue-light 0x063F
  signals; the raw `micom-send <array>` interface is unchanged.
- Full WiCAN sequence mimicry: the conditioning-mode enable/settle, the
  `0x4ED` nav override at 5 Hz, the `0x0C7` burst at 40 ms pacing, and the
  optional `0x4E8`/`0x4CC` cluster countdown; without BMS status the start is
  reported as unconfirmed after the 70 s timeout (never assumed active);
  exhausted start retries end with a cleanup stop burst.
- The cluster countdown is **opt-in** via the *Show preheat countdown* toggle.
  It is off by default because the `0x4E8` frames fight the head unit's own
  destination display and can make it flicker.  The `0x4ED`/`0x0C7` preheat
  sequence is independent of the countdown.
- A BMS `0x2AD` value of `0x10` is treated as active/confirmed (this car
  reports it during a successful preheat).
- A refused `/start`/`/stop` is shown in the UI ("Blocked: <reason>") instead
  of failing silently.
- `0x2AD` `0x00` counts as "off": a stop completes in under a second instead
  of grinding through ~50 s of retries.
- The daemon reports its build version (`ver` in `/status`, shown in the
  footer) and micom send health (`send_ok`/`send_fail`); the installer
  verifies the *running* daemon matches the payload binary and force-restarts
  a stale one (`daemon_fresh` in the result).

## Safety

- READY is a hard QML Start gate; the BMS / factory setting is the authority
  for SoC and utility mode, and those remain advisory notes.
- The 2026-12-08 car-validated preheat run was in **READY / gear 5**; Park has
  not been validated as a state where the BMS accepts the manual start.
- Preheating is refused when the minimum battery temperature is above 21 °C.
- Start and stop bursts retry at most four times, then stop.
- The daemon never starts preconditioning on its own at boot.
- The page does not add a driving lockout; the manifest tile's
  `allow_driving: true` and the page's `drivingPolicy: "allow"` open it in
  motion without a dialog. All controls are available in motion.  Start still
  requires READY, and the charge door defers to the
  daemon/VCU guardrail rather than a QML Park/gear check.
- The charge door is refused only when a charging cable is observed; an
  unknown/stale cable state is advisory.  Gear/Park does not block it while
  the `0x036` decode is unsettled.
- The charge door command is skipped when the door is already in the requested
  state, and a 500 ms cooldown prevents double taps.
- The charge-door state falls back to the commanded state when `0x3AA` is not
  visible on the bus (`door_source = "command"`).

## Test evidence

- `python3 tests/test_daemon.py` on `vcan0`: `0x2FC` b2/b4 temperature with
  transient-zero hold, micom
  `0x0C7`/`0x4ED`/`0x4A2` arrays, the charge-door cable gate (gear gate
  disabled), optimistic feedback, the send-failed path, the session-bus
  Home/Star monitor, the WiCAN sequence tests (unconfirmed timeout, cleanup stop,
  cluster display), the `/logs` tail, the manual USB dump, the error dump
  with its 10-minute rate limit, the `0x30E`/`/stats`/`/env`/stats-export
  path, the compact preheat/charge curve logs (change-only
  writes, decoder round-trip, live `/model` curves) and the no-1 Hz
  `status.json` mirror all pass.
- `python3 tests/test_stats_model.py`: two DC sessions produce a supported
  model, the exact and nearest cells are labelled correctly, an AC session is
  excluded, two preheat sessions produce an 11-minute ETA, the >21 °C cutoff
  holds, a cooling step records the lower buckets, checkpoints repeat, a
  duplicate journal/in-progress sequence and a torn journal tail cannot
  double-count or add samples, a corrupt cell key is rejected, a mid-charge
  restart stays one session, out-of-range pack data is skipped, stale
  battery/SoC samples are skipped, an idle BMS does not reuse the live rate,
  export checks each required file, the aggregate/preheat model survives a
  restart, and the new curve logging test proves unchanged holds add no disk
  bytes, nonlinear preheat curves stay compact, the last curve reloads after
  restart, charge summaries/energy are populated, and rotation keeps 10
  sessions.
- VM evidence (compat-kernel lab VM, synthetic CAN frames on `vcan0` plus
  `/env` battery-care/ambient posts): the real static `battery_daemon` wrote a
  118-byte preheat log and a 109-byte charge log under the configured curve
  dir, `/model` reported complete/summary curves, and the decoder verified the
  footer; this is VM-validated only, not car-validated. Raw CAN ambient/heater
  reads remain deferred to the next minor.
- `python3 tests/test_qt_preheat.py`: 51 offscreen QML cases pass, including
  the charge markers and per-marker sources, ETA formatting and off-state
  visibility, stopping/unconfirmed-stop lockout, stopped-by-vehicle advisory,
  hidden-overlay heartbeat, stale-model clear, daemon-only door guardrail,
  separate stats export endpoint, the 1920/1280 layout budget, header
  separation, honest unavailable copy, block-reason priority, the live heater
  line, and Details close.
- `sh tests/test_logdump.sh`: bundle contents/reason, pruning to five, and
  the no-USB failure all pass.
- `sh tests/test_installer.sh /tmp/battery_usb`: first install, reinstall,
  restore, Hello coexistence, and restore-after-Hello all pass.
- The page compiles, loads and renders in the host Qt 6 Quick Test at 1920 and
  1280 in both themes, and the Details sheet in both themes at 1920.  The
  vendor Qt 5.4 `qmllint` syntax pass is clean for this layout; the vendor
  visible-frame adapter and on-car deployment are still pending.
- The daemon runs on the vendor 4.1.27 kernel (`--help` verified in the VM).
- A `dbus-monitor` capture confirms the micom call carries
  `04 a2 08 ff ff ff df ff ff ff ff`.
- The `CANService`/`micom-send` helper pair is installed by `run_stuff.sh`
  under `/rw_data/battery/bin/` for the legacy install; the package lane's
  vendor-copy places the same pair under `/app/share/scourge/packages/battery/`.
  The VM validates its D-Bus message.  The micom
  whitelist itself is documented in `docs/MICOM_WHITELIST.md` and verified
  on-car with `battery_daemon --micom-check` / `--micom-test`.

**Status:** the page layout, the statistics/model layer and the `0x30E`
decode are offline/VM-validated only (the 1.0.2 curve-logger VM run uses a
compat kernel, synthetic vcan frames and `/env` posts; it is not a car test).
Battery 2.0.0 was deployed as a WIP package to the owner's car on 2026-12-16
with basic live status/feed smoke checks only; formal on-car validation is
pending. The Start/health fresh-telemetry gate and other 2026-12-22 hardening
are vcan/host/package-test validated only and are not recorded as a car
deployment. The 1.0.2 change was never deployed to the car and is not
car-validated; the 2026-12-08 preheat run is the only car-validated battery
behaviour (Park and the opt-in countdown were not validated).

## Known limitations

- `0x30E` byte6 is the WiCAN-profile DC charge-power decode.  It has been
  observed on `can1` (`0x61` ≈ 97 kW during a DC session) but not yet
  calibrated against the factory EV display, so the chart can be wrong until
  that comparison is done.
- The DC grid needs two distinct sessions in a cell before it is trusted, and
  the preheat ETA needs two intervals in every 1 °C bucket from the current
  temperature to 20 °C.  A new car shows "learning" for a while; the live
  2 °C span is the only fallback ETA.
- The preheat ETA integrates battery-care proxy watts; it is a planning aid,
  not a thermal model.
- Model statistics live under `/rw_data/battery/stats/` and are lost if that
  partition is wiped; raw curve logs live under `/log_data/scourge/battery/`
  and are capped/rotated (last 10 sessions per kind, 4 MiB total). Export is
  manual and USB-only; there is no cloud path.
- Raw curve logs currently use the existing QML `/env` ambient + battery-care
  kW feed. They do not log ambient or heater power while the page is not
  loading the app heartbeat; dedicated CAN reads for those values are deferred
  to the next minor version.
- `0x3AA` charge-door state is M-CAN and may be invisible on `can0`; the daemon
  then reports the commanded state.
- `0x326` byte3 bit 2 is the AC connector status. DC fast charging also sets
  the charging bit, which the daemon treats as cable present.
- The gear fallback to `0x036` only works if that frame is visible; otherwise
  the QML relies on `AppNModeModel`. The model clears its gear text after a
  gear change, so the page caches the last non-empty value.
- `0x2FC` byte 3 is not used; the factory CANService only decodes byte 2 as the
  minimum. The page shows the minimum alone.
- The page is a QML overlay inside `AppHomeScreen`, not a separate process/app
  ID.
- UI standards (`docs/ui/styleguide.md`): themed background image and text
  colors (`HomeThemeHelper`, `ConstantModel`), `ConstantModel.FONT_SIZE_*`
  fonts, beep-on-release and slide-off-cancel on every control. Documented
  deviations: English-only strings (centralized in `strings` for a later
  localization pass), the custom switch graphic, and the page's own day/night
  surface palette (there are no stock 3-slice assets in this app).
- The steering-wheel Home/Star key is a session-bus event, not a QML key
  event: the daemon tails `dbus-monitor` on `/tmp/session_appmgr` for
  `NotifyRequestHomeScreen` / `custom_key_value` and bumps `home_seq`, which
  closes the overlay.
- Passive buses are owned by `power-telemetryd` (`--iface`, default `can0`;
  `--aux-iface`, default `can1`).  `battery_daemon` consumes
  `--feed-socket` (default `/run/power-telemetry/feed.sock`); the legacy
  `--iface`/`--stats-iface` options are accepted only as compatibility no-ops.

## Package-platform lane (WIP)

`package/` contains the schema-2 package definition, adapter-path QML,
package-owned unit, signed-bundle builder, legacy-prior inventory and tests.
The package-owned unit consumes `/run/power-telemetry/feed.sock` and declares
`requires: scourge.power-telemetry@1`; the managed manifest is 2.0.0. The
only car-validated battery behaviour is the 2026-12-08 preheat run in
READY/gear 5; 1.0.2 is offline/VM-only and was never deployed or
car-validated, and 2.0.0 has only its 2026-12-16 WIP smoke deployment
(basic status/feed checks). Formal car validation is pending, and the A2
migration
inverse remains WIP/internal. See [`package/README.md`](package/README.md) for
the current model blocker, build/test commands and the refresh steps after
this branch's source changes, and `docs/38-installation-and-migration.md` for
the install/migration flow.
