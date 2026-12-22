# SPEC — Battery app for Ioniq 5 Gen5W (260128)

## 1. Target

| Item | Value |
|---|---|
| Vehicle | Hyundai Ioniq 5 Gen5W (LG/Velix head unit), EU |
| Firmware | `NE_E.EUR.S5W_L.001.001.260128` |
| Platform | x86-64 Linux, Qt 5.4 / QML |
| UI process | `/app/bin/AppHomeScreen` (AppLauncher app ID 11) |
| QML root | `/app/share/AppHomeScreen/qml_eco3.0/` |
| `can0` | **I-CAN** (temperature, SoC, charge connector) — read by `power-telemetryd` |
| M-CAN | cached reads and commands through the micom D-Bus service |
| Feed | `/run/power-telemetry/feed.sock` from package `power-telemetry` |
| Deployment | managed packages (`battery` requires `scourge.power-telemetry@1`; 2.0.0 deployed as a WIP smoke on the owner car 2026-12-16, formal car validation pending; 1.0.2 is offline/VM-only and not car-validated; the only car-validated battery behaviour is the 2026-12-08 preheat run); the legacy USB payload bundles and starts `power-telemetryd` (WIP until car-tested; route deprecated for new installs, see `docs/38-installation-and-migration.md`) |

The head unit's `can0` is I-CAN, not M-CAN. M-CAN data (gear, READY, BMS
precondition state, charge-door module) is not visible there; the QML page
reads those from `AppPHEVModel` / `AppNModeModel`. In Battery 2.0.0
`power-telemetryd` owns all passive CAN reads, cached-frame polling and GPS;
`battery_daemon` consumes the feed and retains M-CAN transmit, state-machine,
QML HTTP (8088), statistics and curve-log duties. M-CAN commands are sent
through `com.lge.car.micom` `/Can` `SetCANMicomRecv`.

## 2. Goals

1. Add a **Battery** app tile to the page-2 app grid and a full-screen overlay.
2. Show battery temperature, exterior temperature, SoC, heater state, and the
   factory conditioning-mode status.
3. Provide a manual preconditioning start/stop toggle.
4. Fully mimic the WiCAN start/stop frames: the `0x4ED` nav override,
   the `0x0C7` burst at 40 ms pacing, and the optional `0x4E8`/`0x4CC`
   cluster countdown, with an idle-only "Show preheat countdown" test.
5. Block Start until the car is in READY, show advisory SoC/utility notes,
   and block preheat when the minimum battery temperature is above 21 °C.
6. Provide an **Open/Close charge door** toggle with no unproven Park/gear
   gate; the daemon vetoes only an observed charging cable and the VCU is
   the authority while driving.
7. Install and restore through the verified USB harness, coexisting with the
   Hello app if it is installed.
8. Record compact, local-only DC charge and preheat statistics on the unit:
   a sparse 1 °C x 5 % SoC grid of 5 kW histograms, and 1 °C preheat buckets
   up to 21 °C split by ambient band.  Keep a delta journal plus a compact
   aggregate, and compute the model on-device.
9. Show one preheat-decision page: a full-width preheat band with the warm-up
   ETA and Start/Stop, a DC panel answering DC power now vs 21 °C at the same
   SoC with a text-coloured cross (current temperature) and a success ring
   (21 °C), and a pack panel with temperature, SoC and the charge door.  The
   same structure adapts to 1920 and 1280.
10. Keep diagnostics and statistics separate: a Details sheet holds the live
    log, diagnostic dump and debug footer; a small explicit **Export stats**
    button writes only the local model data to a USB stick.

## 3. Non-goals

- No firmware flash, updater, bootloader or partition changes.
- No new AppLauncher app ID or separate UI process.
- No automatic preconditioning at boot.
- No patching of AppNavi; the daemon injects the documented `0x4ED`
  precondition frame instead of modifying the factory navigation logic.
- No `QListViewHomePage` swipe page for Battery.

## 4. CAN protocol

### 4.1 I-CAN (`can0`, RX)

| ID | Use | Decode |
|---|---|---|
| `0x2FC` | SoC and battery temperature | byte7 / 2 = percent; byte2 = minimum °C (the factory `CANService` `m_nEVMinBattTempVal`). Byte 3 is not used. |
| `0x326` | charge connector | `(byte3 >> 2) & 3` non-zero = cable connected; `byte4 & 3` non-zero = charging |
| `0x30E` | DC charge power (can1) | byte6 = kW; 0xFF/over-250 is unavailable. `power-telemetryd` reads `--aux-iface` (default `can1`) and the cached-frame fallback; `battery_daemon` consumes `charge_kw` from the feed. |

There is no `0x152` fallback: the factory `CANService` only decodes `0x2FC`.
The daemon holds the last non-zero value through a transient 0 (`--temp-hold-ms`,
default 60 s) and can be switched to Gen2 byte4 with `--temp-byte 4`. The page shows only the minimum cell temperature; there is no max.

### 4.2 M-CAN commands (TX, via micom)

The micom array is `[CAN ID hi, CAN ID lo, DLC, data0..data7]`.

```
START 0x0C7:  00 C7 08 00 00 00 40 03 00 00 00   x3
              00 C7 08 00 00 00 E0 07 00 00 00   x3

STOP  0x0C7:  00 C7 08 00 00 00 00 00 00 00 00   x3
              00 C7 08 00 00 00 E0 07 00 00 00   x3

CLUSTER 0x4E8: 04 E8 08 <tenths|unit> 00 00 00 <dist lo> <dist hi> <flag> 00  (100 ms)
       0x4CC: 04 CC 08 02 00 00 00 00 00 00 00                        (with every 0x4E8)

DOOR  0x4A2:  04 A2 08 FF FF FF FF FF FF FF FF   (arm, all-FF)
              04 A2 08 FF FF FF DF FF FF FF FF   (open, commit)
              04 A2 08 FF FF FF EF FF FF FF FF   (close, commit)
```

D-Bus call:

```
destination  com.lge.car.micom
path         /Can
interface    com.lge.car.micom.can
method       SetCANMicomRecv
argument     array of bytes
```

The factory `EVRemoteChargeDoorOpen/Close(int signalMode)` sets `0xDF`/`0xEF`
only when `signalMode == 1`; all-`FF` is the no-command form.

The same interface's fixed-field method is used by the vendor blue-light
path and is exposed by the helper for other first-party apps:

```
destination  com.lge.car.micom
path         /Can
interface    com.lge.car.micom.can
method       SetCANFixedMicomRecv
arguments    array of bytes (CAN id hi, id lo), int32 start, int32 size,
             int32 data
```

`micom-send fixed <idhi> <idlo> <start> <size> <data>` wraps this call;
Tweaks uses it for CAN 0x063F (status bit 26/2, level bit 12/4).

### 4.3 M-CAN status (cached polling)

These frames are not reliably broadcast on `can0`.  The daemon polls cached
copies with `AskCANMMCANMicomReq` and decodes the replayed frames; the QML
still reads READY/gear from the factory models.  The code also decodes the
frames if they appear as broadcasts (bench tests, other variants):

| ID | Use | Decode | QML source |
|---|---|---|---|
| `0x036` | gear | raw frame kept; `gear_b3` = `byte3 & 3`, `gear_b4` = `byte4 & 0x0F` — the two factory binaries disagree on the byte (AppHomeScreen reads byte3, TmsRemoteApp byte4), so both are reported and the on-car sniff settles it | `AppNModeModel.gearPosRightTxtImg` |
| `0x038` | READY | `(byte0 & 0x0F) == 0x04` | `AppPHEVModel.vcuEvReady` |
| `0x2FC` | min cell temp | byte2 (Gen3High) or byte4 (Gen2); default byte2 |
| `0x2AD` | precondition state | `byte1 & 0x1F`: 00 off, 01 idle, 05 preparing, 10 heating, 15 active | daemon `/status` `precond_raw` |
| `0x2AE` | utility | byte4 01 normal, 06 utility | `AppPHEVModel.utilityMode` |
| `0x3AA` | charge door | `(byte4 >> 1) & 3`: 1 open, 2 closed | daemon last command |

## 5. Daemon

### 5.1 State machine

```
IDLE
  start request, 0x25D mode enabled -> STARTING
  start request, 0x25D mode off -> ENABLING
ENABLING
  enable burst done, 0x25D enabled -> wait 3 s settle -> STARTING
  2 s without 0x25D report -> STARTING (fallback)
STARTING
  burst complete, 0x2AD 0x05 -> PREPARING
  0x2AD 0x10 or 0x15 -> ACTIVE
  70 s without 0x05/0x10/0x15 -> retry (max 4) -> TIMEOUT
PREPARING
  0x2AD 0x10 or 0x15 -> ACTIVE
  70 s without 0x10/0x15 -> TIMEOUT (recovers if 0x10/0x15 arrives later)
ACTIVE
  0x2AD 0x01 for 2 s -> IDLE ("stopped_by_vehicle")
STOPPING
  burst complete, 0x2AD 0x01 -> IDLE
  10 s without 0x01 -> retry (max 4) -> IDLE ("stop_failed")
```

The state machine is best-effort; `0x2AD` is normally M-CAN and the daemon
polls the micom cache.  The QML shows the factory heater state and keeps an
optimistic request state.

### 5.2 Start rules

The BMS / factory setting is the authority for SoC and utility mode.
The QML **blocks Start until the car reports READY** (`AppPHEVModel.vcuEvReady`),
because the BMS refuses `0x0C7` preconditioning in ACC/ON.  SoC < 20 % and
utility mode remain advisory.  The daemon's local start blocks are the
user-requested temperature cutoff: **do not start preheating when the minimum
battery temperature is above 21 °C** (`temp_high`), a stop already in progress
(`stopping`), and the required-telemetry health gate (issue #24): the
`power-telemetry` feed must have delivered a record, be fresh (records are
stale after 30 s) and carry a valid, fresh (15 s) min-cell temperature —
otherwise the 21 °C cutoff would run blind on stale data.  The refusal reasons
are `feed_missing` (no record ever received / socket dropped), `feed_stale`
(no record within 30 s) and `invalid` (records flow but the temperature is
invalid or stale); `/status` reports them via `ok: false`, `telemetry_reason`
and `blocked_reason`, and the QML shows the degraded state and disables Start
(never Stop) while they hold.  READY itself stays with the factory model and
the BMS (section 4.3): M-CAN `0x038` is not reliably visible to the feed on
this head unit, so an unknown READY does not block Start in the daemon.

The 2026-12-08 car run was in **READY / gear 5**; Park has not been validated
as a state where the BMS accepts the manual start.

While the QML keeps a preheat request active and the heater has not engaged, it
re-posts `/start` every 10 s (up to 4 times) to re-nudge the BMS. The nudge is
suppressed when a block reason is present, when the daemon reports `timeout`
(the Stop affordance stays armed), or when battery-care instant power is
visible. While the daemon is already `starting`, those nudges are no-ops; the
daemon's own retry waits the full 70 s countdown.

Because `0x2AD`, `0x25D`, `0x2FC`, `0x326` and `0x036` are not reliably
periodic on the head unit's `can0`, the daemon asks the micom for cached
copies (`AskCANMMCANMicomReq`) every 0.3 s. The micom replays the frame onto `can0`;
the normal RX path updates the state. `/status` reports the ages in
`precond_age_ms`, `batt_cond_age_ms`, `cable_age_ms` and `gear_age_ms`.

### 5.3 Preconditioning sequence (full WiCAN mimicry)

The start/stop frames replicate the WiCAN `i-precondition` firmware.  This
car needs the full **70 s** countdown before a retry; the earlier 10 s retry
cancelled the start before the BMS reported `0x10`.

- If `0x25D` reports conditioning mode **off** (`batt_cond == 1`), the daemon
  first sends the WiCAN enable burst `0x0C7 F0 07` ×3 then `E0 07` ×3, waits
  for `0x25D` to report enabled, waits a further **3 s** settle, and only then
  sends the start burst. A 2 s no-report fallback still sends the start burst.
- While a preheat request is active (`/start` until `/stop`), the daemon sends
  the WiCAN nav override `0x4ED 00 00 00 00 00 10 A0 00` at 5 Hz. The head
  unit's own `0x4ED` says "no nav preconditioning"; without this override the
  BMS ignores `0x0C7`.
- `0x0C7` burst: 3x start (`00 00 00 40 03 00 00 00`) then 3x commit
  (`00 00 00 E0 07 00 00 00`), one frame every **40 ms** (the WiCAN sm tick).
- While a start is in flight (`starting`/`preparing`) **and the Show preheat
  countdown toggle is on**, the daemon injects a `0x4E8` countdown (seconds
  remaining of the 70 s started timeout, retry count in the tenths digit,
  unit YD/KM/M, flag DESTINATION/BLUE_1/BLUE_4) plus `0x4CC`
  (`data[0]=0x02`) every 100 ms. The display is off by default because it
  fights the head unit's destination indicator; the `0x4ED`/`0x0C7` sequence
  is independent.  The display stops once the BMS reports started.
- While a stop is in flight **and the Show preheat countdown toggle is on**,
  and the BMS state is visible, it injects the stop countdown (seconds to the
  next retry, unit FT/MI, flag NONE), hidden at max retries.
- Without any `0x2AD` status on the bus, one burst is sent and after the
  started timeout the daemon reports `timeout` with message
  `requested_unconfirmed`; it never claims `active` without an observed
  `0x05`/`0x10`/`0x15` frame (`precond_confirmed` in `/status`).
- Start retries exhausted -> one cleanup stop burst without stop retries,
  then idle (WiCAN "retries exhausted in once mode").
- The manual "Show preheat countdown" toggle sends the same `0x4E8`+`0x4CC`
  frames standalone **while idle only**, so the display can be tested without
  a preheat attempt and without painting over an active session.
- The factory streaming its own `0x4E8` (detected on can0) backs ours off
  for 3 s.

### 5.4 Charge door

```
IDLE
  open/close request + no observed cable -> OPENING/CLOSING
OPENING
  door state 1 -> "open"
  no 0x3AA on this bus + the door's own dbus-send exited 0 after 1.2 s -> "open" (commanded)
  2 s without feedback -> retry once -> "no_response"
CLOSING
  door state 2 -> "closed"
  no 0x3AA on this bus + the door's own dbus-send exited 0 after 1.2 s -> "closed" (commanded)
  2 s without feedback -> retry once -> "no_response"
```

Gate:

| Condition | Reason string |
|---|---|
| cable observed connected or charging (fresh) | `cable_plugged` |

An **unknown** cable state no longer blocks the door: `0x326` is invisible on
some cars, so "cable unknown" is advisory in the QML ("Cable state unknown —
allowed") and the command proceeds. Only a cable that is actually observed
connected vetoes it.

A stop completes as soon as the burst is done and the BMS reports off
(`0x00`) or idle (`0x01`); without any `0x2AD` on the bus the completed burst
itself is the confirmation. Preconditioning state transitions arrive through
the `power-telemetry` feed (`PT_VALID_PRECOND`); the legacy
`battery_daemon: bms 0x..` transition log is no longer emitted.

Door frames are byte-identical to the decompiled factory TmsRemoteApp
(`EVRemoteChargeDoorOpen/Close`): open = all-FF `0x4A2` then `0x4A2` with
`DF` in data[3]; close = `0x4A2` all-FF then `0x4A2` with `EF` in data[3].
0x4C5 is not a door command (it belongs to the target-SoC path). The factory
applies no Park/cable
gate in the send path (only a remote-service-state whitelist).  Battery still
vetoes an observed charging cable, but the gear/Park check is disabled for now
because `0x036` is not reliable; the QML no longer sends a Park assertion. The command is
skipped when the door is already in the requested state; a 500 ms cooldown
prevents double taps. The door tracks the exit status of **its own**
`dbus-send` child (the burst/dash sends fork separate children whose status
must not be mistaken for the door's).

### 5.5 HTTP API

`127.0.0.1:8088`, JSON, `Connection: close`.

```
GET  /status
GET  /health
GET  /model
GET  /stats
POST /env?ambient_c=C&heat_w=W
POST /start
POST /stop
POST /dash/on
POST /dash/off
POST /chargedoor/open
POST /chargedoor/close
POST /chargedoor/toggle
POST /stats/export
GET  /logs?source=daemon|install|restore
POST /logs/dump
```

`/status` fields: `ok` (false while the required telemetry is unhealthy, see
5.2), `telemetry_reason` (`""`, `feed_missing`, `feed_stale` or `invalid`),
`state`, `precond_raw`, `batt_min_c`, `batt_valid`,
`temp_source`, `soc_pct`, `soc_valid`, `ready`, `utility`,
`blocked`, `blocked_reason`, `dash`, `dash_allowed`, `factory_nav`, `retries`,
`eta_s`, `message`, `park`, `park_known`, `gear`, `cable`, `cable_known`,
`charging`, `door_state`, `door_state_name`, `door_known`, `door_source`,
`door_warn`, `door_opt`, `door_busy`, `door_allowed`, `door_block_reason`,
`door_message`, `batt_cond`, `batt_cond_known`, `gear_raw`, `gear_b3`,
`gear_b4`, `batt_b2`, `batt_b4`, `batt_age_ms`, `precond_age_ms`,
`batt_cond_age_ms`, `cable_age_ms`, `gear_age_ms`, `temp_byte`,
`smack`, `smack_expected`, `smack_ok`, `smack_send`, `smack_monitor`,
`micom_name`, `micom_path`, `dump_state`, `dump_message`, `dump_dir`,
`home_seq`, `home_source`, `last_app_key`, `home_monitor`,
`ver`, `send_ok`, `send_fail`, `last_send`, and a nested `stats` object
(section 5.10).

`/model` returns the curve at the current SoC plus the two markers:
`v`, `model_version`, `soc_pct`, `charge_model_kw`, `charge_model_kw_21`,
`charge_model_n`, `charge_model_source` (`model`/`nearest`/`none`),
`charge_model_valid`, `charge_curve` (`[[temp_c, kw], ...]`, exact supported
cells only), `eta_21c_s`, `eta_low_s`, `eta_high_s`, `eta_source`,
`preheat_curve` and `charge_live_curve`.  Each live-curve object carries
`active`, `available`, `complete`, `elapsed_s`, start/end temperature/SoC,
`energy_wh`, peak power (`peak_w` for preheat, `peak_kw` for charge) and
decimated `points`: preheat points are `[t_s, temp_c, heat_w, ambient_c]`;
charge points are `[soc_pct, charge_kw, t_s, temp_c]`.

`/stats` returns the same statistics object without the main status fields and
includes `curve_state` (`ok`/`error`/`disabled`).  `/env` feeds the QML's
factory-model heartbeat (ambient °C and battery-care watts) into the statistics
layer; values are range-checked and stale after 30 s.  `/stats/export` queues
a background export and returns `{"ok":true,"state":"saving"}`; `/status`
reports `stats_export_state` (`idle|saving|ok|error`), `stats_export_message`
and `stats_export_dir` when the child finishes.  It is independent of
`/logs/dump`.

The daemon also mirrors the main JSON to `/rw_data/battery/status.json`, but
not every second: the HTTP endpoint is the live source; the on-disk mirror is
written at startup, on stable state transitions and a 5-minute heartbeat,
without `fsync`.  This avoids continuous small writes on `/rw_data`.

### 5.6 Send-health semantics (VM-validated on the firmware's dbus 1.8.20)

`send_ok`/`send_fail` count the exit status of each `dbus-send` child. The
firmware's dbus-send 1.8 **without `--print-reply` exits 0 as soon as the
message is queued**, even when the destination service is absent — so
`send_ok` means "accepted by the bus", not "handled by micom". This matches
the factory's fire-and-forget pattern (TmsRemoteApp also sends without
waiting); if the micom service itself is down the head unit is broken well
beyond this app. The daemon never uses `--address` with dbus-send (only
`--system`, which every version supports); `--address` is only used for
`dbus-monitor`, which dbus 1.8 supports.  Cached-frame probe children are
read-only and are excluded from the send counters; a probe killed at its 2 s
timeout is recorded in an ignore list so its SIGTERM exit cannot look like a
failed command.

The exact two-rule monitor invocation was validated in the 260128 VM against
the firmware's own dbus-daemon/dbus-monitor/dbus-send 1.8.20: the Star
signal (`member=custom_key_value` + `   int32 7`) and a routed Home method
call (`member=NotifyRequestHomeScreen`) both appear in the monitor output in
the format the daemon parses. Note dbus 1.8 eavesdropping only sees messages
the bus actually routes, so the Home request is visible exactly when
AppHomeScreen (the destination) is running — which is also the only time the
overlay exists to close.

### 5.7 Session-bus Home/Star monitor

The steering-wheel Home/Star key never reaches QML as a key event. The app
manager delivers it over the session bus whose address `Dbuslaunch.sh` writes
to `/tmp/session_appmgr`:

- **Home request**: method call `NotifyRequestHomeScreen(ay)` on
  `com.lge.hkmc.avn.appfunc.appInterface`, destination `AppHomeScreen`.
- **Star/custom key**: signal `custom_key_value(i)` on
  `com.lge.avn.appmanager.info`.

The daemon runs `dbus-monitor --address <addr>` with match rules for those two
members and bumps `home_seq` (`home_source` = `home` or `star`, plus
`last_app_key` for the custom key). The QML overlay closes whenever
`home_seq` changes. If the bus file or the monitor is missing it retries every
5 s and reports `home_monitor: false`; a stale `guid=` in the address file is
stripped so the monitor reconnects after a bus restart. Options:
`--session-bus-file PATH`, `--dbus-monitor PATH`, `--no-session-monitor`.

### 5.8 Telemetry feed inspection

Battery 2.0.0 opens no CAN sockets.  `power-telemetryd` owns the I-CAN/aux/M-CAN
cached reads and publishes `/run/power-telemetry/feed.sock` plus loopback HTTP
`127.0.0.1:8098`.  For diagnosis on the unit:

```sh
wget -qO- http://127.0.0.1:8098/snapshot
wget -qO- http://127.0.0.1:8098/status
```

`/status` reports `can0_open`, `aux_open`, `subscribers`, cache poll counters
and GPS updates; `/snapshot` carries the same fields with per-source ages.
`battery_daemon /status` shows `telemetry_connected`, `telemetry_seq` and
`telemetry_age_ms`.  The old `battery_daemon --sniff` mode was removed with
the CAN read path.

### 5.9 Logging and USB dumps

The QML **Details** sheet holds the **Live log** console with Daemon/Install
tabs (2 s refresh of the last 40 lines through `GET /logs`), the **Save
diagnostic logs** button and the debug footer.  It is available on both wide
and narrow layouts; the main page stays free of the console.

`POST /logs/dump` queues a bundle and returns 202.  `battery_daemon
--dump-logs [--usb DIR] [--reason TEXT]` runs the same code in one shot.  The
daemon forks itself for the dump, so the HTTP server stays responsive; the
parent reaps the child and reports `dump_state` (`idle|saving|ok|error`),
`dump_message` and `dump_dir` in `/status`.

Each bundle is `battery_logs_<UTC>/` on the stick and contains:

- `daemon.log`, `install.log`, `restore.log`, `manifest-check.log` (last
  256 KB), `result.txt`, `status.json`, `smack_expected`
- `preheat/` and `charge/` `.sbc` curve logs copied from `--curve-dir`
- `state.txt`: version/reason, `uname`, mounts, date/uptime, filtered `ps`,
  `systemctl status/is-enabled battery-daemon`, `power-telemetryd` status,
  `ip -details -statistics link show can0`, `/proc/net/can/*`, daemon/helper
  `SMACK64`/`SMACK64EXEC`, live `/proc/<pid>/attr/current`, `onlycap`, QML
  md5s/markers, `journalctl -b | grep -i battery`, `dmesg | tail`, the micom
  D-Bus name list, and the loopback `/snapshot` + `/status` JSON.

The stick is found through `/proc/mounts` under `/media/usb`, `/media/*` or
`/run/media/*`, preferring removable devices.  There is no filesystem-type
whitelist: the car's exFAT is Tuxera `texfat`.  The mount is remounted rw
before writing.  Only the newest 5 bundles are kept; pruning is symlink-safe.

Triggers:

- Manual: header button, console **Dump**, `POST /logs/dump`, `--dump-logs`.
- Error: micom send failure, preheat start/stop failure, charge-door send
  failure.  Error dumps are limited to **once per 10 minutes**, persisted in
  `last_error_dump` so a daemon restart cannot bypass it.  Manual dumps are
  not throttled.

Test hooks: `BATTERY_USB_ROOT`, `BATTERY_MOUNTS_FILE`,
`BATTERY_ERROR_DUMP_THROTTLE_MS`.

### 5.10 Statistics, compact curves and on-device models

Model statistics are local-only under `/rw_data/battery/stats/` (override with
`--stats-dir`); raw curve logs are separate under
`/log_data/scourge/battery/` (override with `--curve-dir`, unit default).  No
VIN, GPS, charger location or free text is stored.

**Raw preheat/charge curves.**  A 5 s in-memory sample feeds a compact
append-only binary log per session (`.sbc`): a 32-byte `SBCL` header, delta
records only when a meaningful value changes or an event occurs, and a footer
with duration, start/end temperature/SoC, energy, peak power, end reason and
FNV-1a checksum.  Records carry `dt` as a varint from the previous record, so
an unchanged hold adds zero bytes.  Writes are buffered (2 KiB/60 s/event) and
flushed only when dirty; `fsync` happens at session end, never per sample, and
files are never rewritten.  Rotation keeps at most 10 sessions per kind and
caps the tree at 4 MiB.  The current/last session is decoded back on restart;
the HTTP `/model` objects expose decimated points for the main-card charts.
`tools/battery/decode_curve_log.py FILE --summary|--json` decodes files.  The
feature adds no new CAN reads: it uses existing `0x2FC`/`0x2AD`/`0x30E`/
`0x326`/`0x036`/`0x3AA` decode and the existing `/env` ambient + battery-care
kW feed; dedicated ambient/heater CAN decoding is deferred to the next minor.

**Preheat/charge summary.**  The preheat footer records start/end temperature,
energy from trusted battery-care watts and peak W.  The charge footer records
start/end SoC, integrated energy and peak kW for all charge sessions (the
learned DC grid still uses its DC-only rule).  Charge events mark charging
start/stop; a restart ends any open session cleanly on shutdown.

**DC charge grid.**  Samples are taken while `0x326` reports charging (or
fresh `0x30E` power stands in when the cable frame is invisible) and the
battery temperature/SoC are fresh and in range (-20..40 °C, 0..100 %), at most
once per 10 s (also on a 5 % SoC or 5 kW change).  Out-of-range CAN values are
rejected rather than clamped into an edge cell.  Each sample lands in a
1 °C x 5 % SoC cell as a 5 kW power histogram.  A session is written to
`charge.journal` and folded into `charge_agg.bin` only when its peak is at
least **30 kW**, so AC sessions do not pollute the DC curve.  A session ends
after 60 s without charging; an in-progress snapshot is checkpointed every
5 minutes on the stats monotonic clock.  Each session carries a durable
sequence number; the aggregate stores the next/last sequence so a journal or
in-progress replay cannot count one session twice after a crash.  A restart
during one physical charge resumes the interrupted session from its checkpoint
and counts it once when it finally ends.  Journal/in-progress records are
validated (including the cell key) into a temporary array before merging; an
invalid or torn tail is truncated/discarded.  A cell is supported only after
samples from **at least two distinct sessions** (`>=10` samples).  The model
uses the exact cell when supported, otherwise the nearest supported cell
within two temperature and two SoC bins, labelled `nearest` (low confidence).
It never extrapolates beyond that.  `/model` lists the exact supported cells
at the current SoC for the curve; the X and ring markers use the exact/nearest
prediction and report their own source/count.

**Preheat buckets.**  While `0x2AD` is `0x05`/`0x10`/`0x15` and the pack is at
or below 21 °C, the daemon records the minutes spent in each 1 °C bucket from
-20 °C to 21 °C, split into ambient bands (-30..30 °C in 10 °C steps plus an
unknown band) and an all-ambient aggregate.  Battery-care wattage is used only
when it is trusted (preheat active, min cell <= 21 °C); the energy per bucket
is derived from those watts.  Tracking stops immediately when the pack rises
above 21 °C, so no data exists above the target.  A cooling step resets the
current span so the next rise is measured from the lower temperature instead
of skipping buckets.  The ETA integrates the bucket means from the current
temperature to 20 °C; it is shown only when every bucket in that range has
support (two intervals).  Otherwise the live **2 °C span** rate is the
fallback; the 5 °C span is kept for validation and trend display only and
never drives the ETA.  The live rate is cleared when the session ends.  The
QML echoes the factory `pwrInstantHeat` + `pwrInstantBattery` watts and
`ambienTemp` to `POST /env` every 10 s; the heartbeat keeps running while
preheat is active even if the overlay is hidden by Home or another app, and
the daemon treats that feed as stale after 30 s.

**Persistence.**  `charge.journal` is append-only and truncated only when
`charge_agg.bin` is atomically rewritten (at 512 KiB or shutdown); a failed
truncate is reported through `stats_state = "error"` and the durable sequence
still prevents a duplicate fold.  `preheat_agg.bin` is rewritten atomically at
session end/shutdown.  The model files (`charge_model.tsv`,
`preheat_model.tsv`, `model_meta.json`) are regenerated at startup and after
each session; the 5-minute charge checkpoint only rewrites
`charge.inprogress`, not the model files.  There is no per-sample model write.
A partial journal tail or aggregate is validated before it is merged; a torn
tail is truncated to the last complete record.  Raw curve files are decoded
conservatively: a missing/truncated footer marks the session incomplete and
the checksum is verified when present.

**Export.**  `POST /stats/export` queues a child that writes
`battery_stats_<UTC>/` with the aggregates, journal, both model TSVs,
metadata, session log, the `preheat/` and `charge/` `.sbc` curve logs and a
README to the USB stick.  The HTTP loop stays responsive; `/status` reports
`stats_export_state`/`_message`/`_dir`.  The child remounts the stick rw and
checks each required model TSV, `model_meta.json` and the README individually;
the export is `error` unless all of them were written.  A missing USB mount
also leaves the daemon state at `error` so the UI cannot erase the failure on
the next poll.  This is deliberately separate from the diagnostic log dump,
which also copies the curve logs.

## 6. QML integration

### 6.1 Layout rule

The top **90 px** are the system status bar. The Battery overlay starts at
`y: ConstantModel.MENU_BAR_Y` and is `DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y`
(630 px) high. See `docs/ui/UI_CONTEXT.md` in this repo.

### 6.2 Tile + overlay

`QHMI_HomeScreenMain_Advanced.qml` is patched to:

1. Add `BatteryTile` to the app grid using the shared `firstEmptySlot`
   allocator. It follows Hello/WiFi/Tweaks and may land on page 2 or page 3.
2. Place it at the first empty cell, or the second empty cell when Hello is
   present (`nthEmptyIndex(menuPage2.pageModel, 0|1)`).
3. Add `BatteryPage` as a full-screen overlay at `z: 2000`, initially hidden.
4. Open it with `batteryOverlay.open()`, close with `close()`; the page owns
   its visibility (`requested && !AppHomeModel.isAtOtherApp`).
5. Close triggers: the Home button, `onButtonBackClicked`,
   `isAtOtherApp` going true, `currentScreen`/`currentHomeAdvancedPageIdx`
   changing, `requestHomeByPP`, and a `home_seq` bump from the daemon's
   session-bus Home/Star monitor.
6. A full-screen input shield (`preventStealing`, all buttons, wheel
   accepted) keeps clicks from reaching the home grid or another app's
   surface; content sits at `z: 2` above the shield at `z: 1`.

The `QListViewHomePage` model and page count are unchanged.

**Page layout.**  The content band is 630 px high.  The page carries a 64 px
app bar (title, live-service dot, notices count, Details and Home) and a 24 px
outer margin.  One full-width preheat band (228 px) holds the state chip, the
warm-up ETA (80 px for a number, 42 px for text such as **Target reached**), the
range, the 78 px Start/Stop button, the live battery-care power while the
heater runs, and the pack-temperature panel.  Before the first session it is
the static runway (−10…30 °C with the 21 °C target and projected label); once
a current/last session curve exists it becomes the **preheat curve chart**
(battery temperature vs elapsed time, target line, current temperature, and
the caption with session duration and live battery-care kW).  Below it the DC panel (62 %) shows **Predicted now** versus
**At 21 °C** with the absolute gain and the learned curve when idle; while
charging it switches to the **live charge session** (current kW, energy
added, peak kW, SoC range, elapsed time, power-vs-SoC curve).  The pack panel
(38 %) lists state of charge against the 20 % floor, the outside temperature
and the charge-door switch.  At 1280 the same structure narrows
(DC 63 % / pack 37 %); there is no separate narrow-column layout.  The centre
chart plots DC power against battery temperature at the current SoC, with a
text-coloured cross at the current temperature and a success ring at 21 °C.
The curve and both markers come from one `/model` snapshot (the model temp, SoC
validity and SoC are in that response), so the labels cannot describe different
moments; if `/model` is unavailable the whole snapshot is cleared rather than
mixed with `/status`, and the panel shows one unavailable state instead of
placeholder numbers.  The pack panel keeps one decimal of SoC and shows `--` when
SoC is invalid.  Unsupported 1 °C bins break the line instead of drawing a false
segment.  The Details summary carries each marker's exact/nearest source and
sample count, so a nearest-cell marker is labelled low confidence.  The
preheat band owns the warm-up ETA, the battery-care watts and the Start/Stop
button.  The model ETA stays visible when preheat is off, labelled **If started
now**; a pack at or above 21 °C shows **Target reached** with **No warm-up
needed** instead of advertising a stale model estimate.  The live 2 °C rate is
only used while the BMS reports an active warm-up and is cleared when the
session ends.  The charge door is a compact row in the
pack panel; warnings are not a permanent card, the app bar shows a notice count
and the Details sheet lists them (long notices wrap).  The main page has no
console, countdown toggle or debug footer.

**Theme.**  Text and accent roles come from `HomeThemeHelper`
(`normalTextColor`, `normalContentTextColor`, `pressTextColor`) and the surfaces
are the documented SCOURGE day/night pair keyed on
`AppHomeModel.dayLightSuffix`; no literal card, border or status colour remains
on the page.  The Canvas chart repaints when the theme flips.  The palette keeps
green for charging/target states, amber for advisories and red for failures, so
state is never carried by the accent alone.

**Details sheet.**  A modal sheet inside the overlay (z 40) holds the
Notices list (all warnings, wrapped in a scrollable column when long), the
**Show preheat countdown** toggle, the **Export drive statistics** button, the
**Save diagnostic logs** button, the Daemon/Install service log, the statistics
summary and the debug footer.  Stats export and log dump are
separate actions.  Closing the overlay closes the sheet.

**Motion.**  The page does not add a driving lockout.  The manifest tile opts
in with `allow_driving: true` and the page declares
`property string drivingPolicy: "allow"`; the platform adapter honours that
only with the manifest opt-in and opens the page in motion with no dialog or
per-session acknowledgement. A manifest block is never bypassed by the page
property. All controls stay available while the car is in motion; the preheat
Start gate is READY (a BMS
requirement), and the charge door defers to the daemon/VCU guardrail rather
than a QML Park/gear check.

### 6.3 New files

| File | Purpose |
|---|---|
| `HomeScreen/BatteryPage.qml` | the overlay, polling and controls |
| `component/BatteryTile.qml` | page-2 app-grid tile |
| `component/BatterySwitch.qml` | toggle switch |
| `battery/battery_icon_n.png` | white line-art battery icon |
| `battery/battery_icon_d.png` | dim variant |

### 6.4 Data sources in QML

| Value | Source |
|---|---|
| battery temp, SoC, cable, charge door | daemon (I-CAN) |
| DC charge power | daemon `0x30E` byte6 on `can1` (cached fallback), `/stats` |
| charge model curve and X/ring markers | `GET /model` (`charge_curve`, `charge_model_kw`, `charge_model_kw_21`, source/confidence) |
| preheat curve chart | `GET /model` `preheat_curve` (`active`, `available`, `elapsed_s`, `points` `[t, temp, heat_w, ambient]`) |
| live charge session chart and summary | `GET /model` `charge_live_curve` (`active`, `elapsed_s`, `energy_wh`, `peak_kw`, `points` `[soc, kw, t, temp]`) plus `/status` `charge_kw`/`charging` |
| preheat ETA and rates | `/status` `stats.eta_21c_s` / `eta_low_s` / `eta_high_s` / `eta_source`; live 2 °C fallback |
| gear / Park | `AppNModeModel.gearPosRightTxtImg` (fallback `gearPosLeftTxtImg`); the raw `signalGEAR_TYPE(int)` is cached, and the last non-empty text is kept because the model clears the display string after a gear change |
| READY | `AppPHEVModel.vcuEvReady` |
| utility mode | `AppPHEVModel.utilityMode === 2` |
| SoC fallback | `AppPHEVModel.batLevel` |
| battery-care instant power | `AppPHEVModel.pwrInstantHeat` + `AppPHEVModel.pwrInstantBattery` (W, shown as kW); echoed to `POST /env` every 10 s |
| exterior temperature | `appClimateModel.ambienTemp`; echoed to `POST /env` every 10 s |

All factory-model reads are guarded with `typeof`. The charge-door switch is
enabled whenever the service is up and the daemon's `door_allowed` is true.
The page does not add a Park/gear or cable gate of its own; an observed cable
is reported by the daemon (`door_block_reason = "cable_plugged"`), and the VCU
is the authority while driving.

`AppPHEVModel.heatBatteryPercent` is the factory Electricity Use widget's
battery-care **share** of current electricity use (the widget reads the same
family of values for its `batCarePercent` tile), not heater strength or a duty
cycle. A 0% share does not mean the heater is off, so the page does not use it
for the heater state. The instant power fields are the useful indicator:
`pwrInstantHeat + pwrInstantBattery` is shown as kW, either channel may be
negative (unavailable), and both negative means the page shows `—`. `0x2AD`
remains the authoritative preconditioning state.

The page shows the daemon's control state, not an externally started factory
navigation preheat: the daemon deliberately does not adopt `0x2AD` `0x05`/`0x15`
while idle. `/status` still reports `precond_raw` and `precond_confirmed` for
diagnosis, and instant power is shown even when the switch is Off.

## 7. Installer (legacy USB route — deprecated for new installs)

Use `docs/38-installation-and-migration.md` for the manager-first installation
and migration flow; this route is retained for existing historical/build-5
installs and rollback. `run_stuff.sh` (revision 1) follows the Hello harness:

1. Verify `manifest.md5`.
2. Pick the Advanced variant:
   - contains `BATTERY_PAYLOAD_260128` + `HELLO_PAYLOAD_260128` -> hello
   - contains `BATTERY_PAYLOAD_260128` -> plain
   - contains `HELLO_PAYLOAD_260128` -> hello
   - matches the 260128 reference -> plain
   - otherwise abort.
3. Back up the current Advanced QML; keep the first pre-install file as
   `backup/latest` even across reinstalls.
4. Remount `/` rw, install assets, both daemons (`battery_daemon` and
   `power-telemetryd`), their services and QML.
   - Read the installer's own SMACK label from `/proc/self/attr/current`
     (`_` in the normal initial-root/USB flow) and stamp it as
     `security.SMACK64EXEC` on the daemon and on copies of `dbus-send` /
     `dbus-monitor` under `/rw_data/battery/bin/`. The readback must match or
     the install fails; there is no silent fallback.
   - Remove each destination before copying: `cp -f` keeps the destination
     inode and its xattrs, so a stale exec label would otherwise survive.
   - Copy the vendor `dbus-send` to `/rw_data/battery/bin/CANService` and
     install the `/rw_data/battery/bin/micom-send` wrapper; stamp both with
     the same label.  The daemon sends every CAN frame through the wrapper,
     which keeps the whitelisted `CANService` process alive.  The wrapper
     accepts raw `SetCANMicomRecv` frames and the
     `fixed <idhi> <idlo> <start> <size> <data>` form for
     `SetCANFixedMicomRecv` (used by Tweaks).  Consumers must check for that
     method string before reusing the helper: an older raw-only wrapper would
     treat `fixed` as a raw array and still exit 0.  A normal no-reply is
     treated as queued (exit 0), while a real D-Bus transport error (unknown
     service/method, access denied) exits non-zero so `send_fail` is
     meaningful.  See `docs/MICOM_WHITELIST.md`.
   - Write the expected label to `/rw_data/battery/smack_expected`; the
     daemon reports `smack`, `smack_expected`, `smack_ok`, `smack_send`,
     `smack_monitor`, `micom_name` and `micom_path` in `/status`.
   - After starting the service, read the live daemon's
     `/proc/<pid>/attr/current` into `daemon_smack`; a mismatch is reported
     as `smack_check=mismatch` and fails the install.
   - `SmackProcessLabel=` is deliberately not used: the vendor 4.1.27 kernel
     only implements the `current` procattr, so systemd 225 fails with
     status 237/SMACK_PROCESS_LABEL.
5. Clear QML caches.
6. Enable and start `power-telemetryd.service`, then `battery-daemon.service`
   (so the feed socket exists), while `/` is still rw.
7. Remount `/` ro.
8. Restart `AppHomeScreen` via AppLauncher app ID 11. The installer refuses a
   manager-owned unit, requires fresh running payload-matched daemon processes
   and a successful UI relaunch, and fails on systemctl/UI failures;
   `run_stuff_restore.sh` propagates service disable/removal/reload failures as
   `services=FAIL` and reports preserved manager-owned units as a conflict.

   The schema-2 package lane (1.0.1+) does not use these legacy helper paths.
   Its `vendor-copy` system change writes the owner-pinned vendor `dbus-send` to
   `/app/share/scourge/packages/battery/bin/CANService`, and its unit and
   `micom-send` wrapper default to that package-owned path. The legacy
   `/rw_data/battery/bin/` pair above remains the A1/A2 prior for adoption and
   migration; a migration must not retire a path the incoming bundle's
   vendor-copy owns.

Environment overrides used by the offline test:
`BATTERY_PATH`, `BATTERY_QML_ROOT`, `BATTERY_RW_DIR`, `BATTERY_SERVICE`,
`BATTERY_SMACK_SELF` (force the expected label), `BATTERY_DAEMON_SMACK`
(force the runtime readback). The live path never sets the last two.

## 8. Coexistence with Hello

- The installer never touches `HelloTile.qml`, `HelloPopup.qml`,
  `HelloButton.qml`, or the `hello/` assets.
- When Hello is present, the Hello-patched Advanced file is used as the base.
  Hello occupies the first empty page-2 cell; Battery uses the second.
- Restore returns the exact pre-install file, so a Hello install remains
  intact.

## 9. Test evidence

| Test | Result |
|---|---|
| `tests/test_daemon.py` on `vcan0` | pass (0x2FC b2/b4 + transient-zero hold, micom 0x0C7 at 40 ms, 0x4E8/0x4CC cluster display, 0x4ED nav override, conditioning-mode enable/settle, unconfirmed timeout, cleanup stop burst, factory door frames 0x4A2 (arm/open/close), door gates, optimistic feedback, door send-fail not masked by dash frames, BMS 0x00 stop exit, cluster display without preheat, unknown-cable door, 0x25D batt_cond, 0x036 raw gear, session-bus Home/Star monitor, `/logs` tail, manual USB dump, error dump + 10 min rate limit, `power-telemetryd` snapshot/feed, `0x30E` / `/stats` / `/env` / trust heuristic / stats export) |
| `tests/test_stats_model.py` (host) | pass (two DC sessions → supported model, exact and nearest cells, AC session excluded, two preheat sessions → model ETA, >21 °C cutoff, cooling-step buckets, checkpoint cadence, duplicate journal/in-progress sequence skipped, torn journal tail truncated without adding samples, corrupt cell key rejected, mid-charge restart stays one session, out-of-range pack data skipped, invalid battery/SoC samples skipped, idle BMS does not reuse the live rate, required-file export success/failure, aggregate/preheat restart persistence) |
| `tests/test_qt_preheat.py` (host Qt 6 offscreen) | pass (51 cases: preheat start/stop/READY/21 °C, optimistic/timeout affordances, factory watts, model markers and per-marker sources, ETA formatting and off-state visibility, stopping/unconfirmed-stop lockout, stopped-by-vehicle advisory, hidden-overlay heartbeat, stale-model clear, daemon-only door guardrail, stats export endpoint, layout budget at 1920/1280, header separation, honest charge-state copy when the service is down, block-reason priority over the READY gate, live heater power line, target-reached ETA copy, Details close); package adapter Qt test adds degraded-telemetry Start-block/Stop-available coverage |
| `tests/test_logdump.sh` | pass (bundle contents, reason, pruning to 5, no-USB failure) |
| `tests/test_installer.sh` | pass (install, reinstall, restore, Hello, restore-after-Hello) |
| `qmllint` (vendor Qt 5.4, 260128 VM) | syntax pass for this page layout; the visible-frame adapter and on-car deployment remain pending; host Qt 6 Quick Test compiles/loads it at 1920 and 1280 |
| daemon `--help` on vendor 4.1.27 kernel | pass |
| `dbus-monitor` capture of the micom call | `04 a2 08 ff ff ff df ff ff ff ff` |

The page layout, the statistics/model layer, the compact curve logger, the
main-card charts and the 0x30E calibration are **offline/VM-validated only**
(host tests plus a compat-kernel VM with synthetic vcan frames and `/env`
posts: 118-byte preheat and 109-byte charge `.sbc` logs decoded cleanly).
Battery 2.0.0 was deployed as a WIP package smoke on the owner's car
2026-12-16 (basic status/feed checks); formal car validation is pending. The
2026-12-22 fresh-telemetry Start/health gate is vcan/host/package-test
validated only. The 1.0.2 change was never deployed to the car and is not
car-validated; the 2026-12-08 preheat run in READY/gear 5 is the only
car-validated battery behaviour (Park and opt-in countdown not validated).
Battery 2.0.0's 2026-12-16 car deployment is a basic status/feed smoke only.

## 10. Known limitations

- `0x3AA` charge-door state is M-CAN and may be invisible on `can0`; the daemon
  then reports the commanded state (`door_source = "command"`).
- `0x326` byte3 bit 2 is the AC connector status. DC fast charging also sets
  the charging bit, which the daemon treats as cable present.
- `0x30E` byte6 is the WiCAN-profile DC charge-power decode.  It has been
  observed on `can1` (`0x61` ≈ 97 kW during a DC session) but has **not** been
  calibrated against the factory EV display yet; the chart can be wrong until
  that comparison is done.
- The DC grid needs two distinct sessions in a cell before it is trusted, and
  the preheat ETA needs two intervals in every 1 °C bucket from the current
  temperature to 20 °C.  A new car therefore shows "learning" for a while; the
  live 2 °C span is the only fallback ETA.
- The preheat ETA is a bucket integration of battery-care proxy watts, not a
  thermal model.  It is a planning aid and can be off in strong wind, after a
  cold soak, or when the pack heater cycles.
- Model statistics live under `/rw_data/battery/stats/` and are lost if that
  partition is wiped; raw curve logs live under `/log_data/scourge/battery/`
  and are capped/rotated (10 sessions per kind, 4 MiB total). Export is
  manual and USB-only; there is no cloud path.
- Raw curves log ambient/battery-care kW only while the QML `/env` heartbeat
  runs; dedicated CAN reads for ambient, heater power or charger current are
  deferred to the next minor version.
- The `0x2FC` temperature byte depends on the CAN generation (byte2 on
  Gen3High, byte4 on Gen2).  The default is byte2; `--temp-byte 4` selects
  byte4.  The footer shows both bytes so one car run settles it.
- The page is a QML overlay inside `AppHomeScreen`, not a separate process/app
  ID.
- Passive bus selection moved to `power-telemetryd` (`--iface` default
  `can0`, `--aux-iface` default `can1`).  `battery_daemon` consumes
  `--feed-socket` (default `/run/power-telemetry/feed.sock`); legacy
  `--iface`/`--stats-iface` arguments are accepted as no-ops.
- The gear fallback to `0x036` only works if that frame is visible; otherwise
  the QML relies on `AppNModeModel`.
