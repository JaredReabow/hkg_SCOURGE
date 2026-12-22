# 35 — Power telemetry: the on-car source map and feed

TARGET: Ioniq 5 Gen5W_L (EU, firmware `NE_E.EUR.S5W_L.001.001.260128`),
2022 long-range RWD with the **72.6 kWh** pack (the 77.4 kWh pack arrived
with the July 2022 changeover).

**Status: WIP / offline-validated and VM-testable; deployed as WIP packages
to the owner's car on 2026-12-16 (`power-telemetry` 0.1.0, `battery` 2.0.0)
with basic live status/feed smoke checks, formal car validation and sign-off
pending.** The individual CAN/D-Bus decodes below were exercised on the
owner's car on 2026-12-15 as read-only source research, not a 1.0.2 package
validation; `power-telemetryd` and the battery feed consumer have host/VM
tests. The 2026-12-22
feed-parsing hardening (minimum DLC, finite/range DMS/GPS, guarded JSON) is
offline/vcan-validated only; the exact rebuilt manifest is not recorded as
car-deployed. Nothing here is flashed or installed by this document. For the
manager-first install/migration flow see `docs/38-installation-and-migration.md`.

## 1. Why a single reader

`battery_daemon` used to own its own CAN sockets, micom cached-frame polling
and I-CAN decoders.  That made battery control, statistics, HomeScreen and a
future ABRP forwarder duplicate the same reads.  `power-telemetry` now owns
the one read path and publishes a fixed record:

- one daemon (`power-telemetryd`), no file logger and no status file;
- one Unix `SOCK_SEQPACKET` feed at `/run/power-telemetry/feed.sock`;
- loopback HTTP snapshot/status on `127.0.0.1:8098`;
- consumers (`battery`, `abrp`) are separate packages that require the
  `scourge.power-telemetry@1` capability.

The battery package keeps its control daemon, HomeScreen UI, statistics and
curve logs.  Its `--feed-socket` replaces its CAN/GPS reads.

## 2. Sources and validated decodes

| Field | Source | Bus / method | Observed rate | Decode |
|---|---|---|---|---|
| Speed | I-CAN `0x1AB` | can0 raw | 10 Hz | `(d6 + ((d7 & 3) << 8) + 1) * 0.5` km/h; live frame `… 60 39 00` = 29 km/h. Unit flag `(d3 >> 6) & 3`, 0 = km/h (1 falls back to mph). |
| Outside temperature | I-CAN `0x226` | can0 raw | 10 Hz class | byte 3 signed °C; `0xFF` is no-data. `AppClimateModel::setAmbientTempC` uses the same byte. |
| Display SoC | I-CAN `0x2FC` | can0 raw | ~2 s cached | byte 7 / 2, valid 0..200 half-percent units; `0xFF` invalid. |
| Min cell temperature | I-CAN `0x2FC` | can0 raw | ~2 s cached | byte 2 signed °C (Gen3High); byte 4 is kept as the Gen2 alternate. Byte 3 is **not** a max-temperature field. |
| Charge connector / charging | I-CAN `0x326` | can0 raw | ~2 s cached | cable: `((d3 >> 2) & 3) != 0 \|\| charging`; charging: `(d4 & 3) != 0`. `is_charging` is true only while this charge bit is set. |
| DC charge power | `0x30E` | can1 raw (or cached replay) | ~5 Hz | byte 6 kW when <= 250; `0xFF` unavailable. This is DC charge power, not net pack power. |
| Gear / parked | M-CAN `0x036` | micom cached replay | ~2 s | raw frame kept; `gear = d4 & 0x0F`, parked = gear 0. Factory binaries disagree on byte 3 vs byte 4; both raw bytes are exposed. |
| READY | M-CAN `0x038` | broadcast/replay | as seen | `(d0 & 0x0F) == 4`. |
| Preconditioning state | M-CAN `0x2AD` | micom cached replay | ~2 s | `d1 & 0x1F`: 00 off, 01 idle, 05 preparing, 10 heating, 15 active. |
| Battery conditioning | M-CAN `0x25D` | micom cached replay | ~2 s | `(d5 >> 6) & 3`. |
| Utility mode | M-CAN `0x2AE` | broadcast/replay | as seen | byte 4 == 0x06. |
| Charge door | M-CAN `0x3AA` | broadcast/replay | as seen | `(d4 >> 1) & 3`; warning/option bits also exposed. |
| Factory countdown active | I-CAN `0x4E8` | can0 raw | as seen | any non-zero factory frame marks `factory_nav`, so battery backs off its own countdown. |
| GPS lat/lon/heading/elevation | session D-Bus `com.lge.hkmc.avn.appnavi.compass.rotate` `SetRotate` | `dbus-monitor` | ~5 Hz while active | `int32` heading + DMS lat/lon strings + altitude string, parsed by `power-telemetryd`. |
| System UTC | unit clock | `CLOCK_REALTIME` | each record | `utc_ms` in every feed record. |

The micom cached-frame poll asks for `0x2AD`, `0x25D`, `0x2FC`, `0x326`,
`0x036` and `0x30E` one at a time every 300 ms. Unknown sources are exposed
with their validity bit clear and an age of `-1`; consumers must not turn a
missing value into zero. Each CAN ID enforces its minimum DLC before decoding
(short/truncated frames are ignored rather than reading stale bytes), and
GPS/DMS parsing rejects non-finite or out-of-range values. Serialized numeric
fields are guarded against non-finite output.

### 2.1 Fields the head unit cannot supply

The following are absent from the head-unit bus and from every checked D-Bus
or cached-frame path:

- HV pack voltage
- HV pack current
- signed net HV pack power
- **maximum** cell temperature
- cell voltages / cell temperatures beyond the min temperature
- SOH

The BMU UDS source (`22 01 01` to `0x7E4`, response `0x7EC`) is in §3.  On
2026-12-15, in READY/parked, the head unit produced no `0x7EC` response after
all of these read-only attempts:

1. micom CAN-TP `SetCANTPMicomRecv` to `0x7E4` with `10 03` and `22 01 01`;
2. raw M-CAN `SetCANMicomRecv` ISO-TP `03 22 01 01`;
3. raw C-CAN/B-CAN `SetCCANMicomRecv`/`SetBCANMicomRecv`;
4. monitoring `can0`/`can1` and the micom feed for the response.

The same micom CAN-TP path answered VESS (`0x6FD`/`0x6FC`) normally, so this
was not a helper/whitelist failure.  The working hypothesis is that the BMU
is not reachable through the head unit's exposed buses (likely G-CAN only
for diagnostics).  An OBD2 reader on the diagnostic connector is therefore
required for HV voltage/current/pack power/max cell temperature.

### 2.2 Additional ABRP fields researched on-car (2026-12-16)

Read-only follow-up research against the live head unit (session/system D-Bus,
rootfs binaries/QML and `/log_data/dltlog`) found the following candidate
sources for ABRP fields not currently sent:

| ABRP field | On-car source found | Confidence / caveat |
|---|---|---|
| `est_battery_range` | Session D-Bus `com.lge.hkmc.avn.appfunc.appphev` `/PhevInterface` method `get_distance_to_empty` returns `int32` km. Observed 77 -> 75 -> 69 as SoC fell. | **Strong / immediately usable**; correlate to dashboard DTE (`display_DTE + dteAdd`) on a stable drive to confirm offset/refresh. |
| `odometer` | CAN `can1` IDs `0x5B0` or `0x5D0`; `MOFManager`/`TmsFgApp` `SystemSocketInterface::parsingOdometer` decodes 24-bit little-endian bytes 0-2 × 0.1 km. DLT logs show e.g. `60665.4` km, and `AppHomeScreen` has `CF_Clu_Odometer`/`currentOdometer`. | **Strong decoder evidence**; 4 s raw capture did not happen to contain the frame, so confirm periodicity/polling on a longer capture. |
| `hvac_power` | `AppHomeScreen` already decodes climate power signals: `DATC_ClmtPwrCnsmptn_W`, `DATC_ClmtPwrSum_Wh`, `DATC_PtcPwrCnsmptnVal`, `DATC_BattCompPwrCnsmptn_W/W2`, `CR_Datc_ClimatePowSum_Wh`, `CR_Datc_PTCPwrCon_W`, `CR_Datc_AcnCompPwrCon_W`. | **Source exists internally**; not exposed over D-Bus and CAN ID/byte layout still to be mapped. `AppPHEVModel.climatePercent` is only a trip energy share, not instantaneous kW. |
| `is_dcfc` | `AppPHEVModel.fastChgSts` / `stdChgSts` / `batChgSts` from `CF_Bms_ChgSts` (fast vs normal charging). | **Source exists internally**; probe against AC/DC charging; OBD `220101` `B15:6` (`CHARGING_DC`) is the known external fallback. |
| `tire_pressure_fl/fr/rl/rr` | Hidden `AppNMode` test screen reads `PRESSURE_FL/FR/RL/RR` and `STATUS_TPMS` from `GW_HU_PE_14` via `AppNModeModel.pressure*CAN`/`statusTpmsCAN`; also `AppHomeScreen` has `PRESSURE_FL` slots. | **Head unit decodes values**; CAN ID/byte layout or D-Bus exposure still to be found. External fallback: OBD `22C00B` (0x7A0) `B10/B15/B21/B27 × 0.2` kPa. |
| `hvac_setpoint`, `cabin_temp` | `AppClimateModel`/`AppPHEVModel` carry setpoint display signals (`DATC_DrvTempDispC/F`, `CF_DATC_TempDisp_Sts`, `CR_EV_DepartSet1_TempSet`); no live cabin-temperature property found on the head unit D-Bus. External OBD HVAC PID `220100` (0x7B3) exposes `HVAC_IAT` `B11/2-40` °C and `HVAC_AAT` `B12/2-40` °C. | **Setpoint model exists internally; cabin temp likely OBD-only**; needs dashboard/HVAC correlation. |
| `capacity`, `soe` | Known pack capacity 72.6 kWh for the 2022 long-range RWD pack; `soe = SoC/100 × capacity`. | **Derivable now** without new head-unit polling; confirm whether ABRP should receive nominal vs usable capacity. |
| `soh` | No head-unit source found; OBD `220105` `[B34:B35]/10` %. | External OBD/WiCAN only. |
| `voltage`, `current`, `power` | No head-unit pack source; confirmed earlier BMU `0x7E4/0x7EC` unreachable and no other CAN/D-Bus source found; OBD `220101` still the source. The head unit does expose drivetrain motor power (note below), but that is not pack-terminal power. | External OBD/WiCAN only. |
| `kwh_charged` / energy added | OBD `220101` has `KWH_CHARGED` (`B49:B52` /10) and `HV_AH_CHARGED`; no head-unit cumulative energy counter found. | External OBD/WiCAN only. |

Head-unit drivetrain power is not HV pack power.  A 25 s raw CAN capture
while driving on 2026-12-19 decoded `can0`/`can1` `0x253` (~5 Hz,
`MCU_MG1PowerAvnKwValue` / `AppPHEVModel::pwrInstantDrivingKw`):

- field `raw = d5 | ((d6 & 3) << 8)` is signed 10-bit little-endian
  (two's complement, `0x1ff` invalid), **1 kW per count**;
- observed **+1..+12 kW** accelerating 20→30.5 km/h and **−1..−12 kW**
  regenerating while decelerating 30→11 km/h, with 0 at coasting
  (positive = motoring/discharge, negative = regen);
- cross-check `can1` `0x397` bytes 2–3 (signed 16-bit little-endian,
  `MCU_Mg1MotPower_Wh`) rose 149→163 Wh during the acceleration and fell
  to 154 Wh during regen.

This is motor/drivetrain power only (it excludes HVAC, DC-DC/auxiliary loads
and conversion losses), so `power-telemetryd` does not expose it as HV pack
power and ABRP does not send it.

## 3. WiCAN / OBD reference (external source)

The high-quality external source for the missing fields is the BMU on OBD:

- request `220101` / `220105`, header `7E4`, response `7EC` (ISO-TP).
- WiCAN Pro exposes a configurable TCP endpoint: standard firmware defaults
  to port `35000`; some units use port `3333`. Use the unit's own configured
  address (no LAN addresses are recorded in this repository).
- `220101` fields:

| ABRP / use | Expression | Notes |
|---|---|---|
| SOC | `B10 / 2` | BMS/dashboard SoC |
| HV current | signed `S17:S18 / 10` A | positive = discharge (OVMS/canair convention) |
| HV voltage | `B19:B20 / 10` V | |
| signed pack power | `HV_V * HV_A / 1000` kW | positive = discharge, negative = regen/charge |
| max cell temperature | `S21` °C | the field ABRP/head unit lacks |
| min cell temperature | `S22` °C | cross-check against `0x2FC` |
| charging | `B15:7` | `is_charging` must use this/charge state, never power sign |
| DC charge | `B15:6` | |
| AC plug | `B15:5` | |
| HV relay | `B15:0` | |

`220105` is optional for the core fields and adds SOH (`[B34:B35]/10` %),
available power/regen power, cell-voltage delta, and module temperatures
6–16.  The sign convention must be confirmed against a live charging and
regen session before sending ABRP `power`/`current`; ABRP expects positive
power on discharge and negative on regen/charging.  `is_charging` is a
separate boolean.

Do not treat `0x30E` as net pack power; it is DC charge power only.

## 4. `power-telemetryd` protocol

Shared record definition: `packages/common/power_telemetry_feed.h`
(`power_telemetry_record_t`, magic `PTF1`, version 1).

- Socket: `AF_UNIX`, `SOCK_SEQPACKET`, `/run/power-telemetry/feed.sock`.
- Each record is one fixed-size record; a new subscriber first receives the
  latest built record when one exists, then the next samples (default 1000 ms
  cadence).
- Record size: 368 bytes. Fields: UTC/monotonic timestamps, speed,
  lat/lon/elevation/heading, SoC, min/max cell temperature, HV V/A/kW, outside
  temperature, DC charge power, gear, precond, batt conditioning, door, cable,
  charging, parked, factory countdown flag, raw `0x2FC`, `0x036` and `0x4E8`
  frames (the cluster raw bytes let Battery ignore echoes of its own countdown),
  and per-source monotonic timestamps.
- `valid_mask` bits are in the header; `PT_VALID_TEMP_MAX` and `PT_VALID_HV`
  are never set by this head-unit producer.
- Slow subscribers drop samples for that subscriber (counter exposed in
  `/status`) rather than blocking the reader.  There is no per-subscriber
  queue.

HTTP loopback API (`127.0.0.1:8098`, declared in the manifest):

- `GET /health` → `{"ok":true}`
- `GET /snapshot` → current fields, valid flags, ages
- `GET /status` → version, counters, `subscribers`, `cache_polls`,
  `cache_failures`, `cache_timeouts`, `gps_updates`, `dropped_samples`,
  `can0_open`, `aux_open`, `micom_helper`, and embedded `snapshot`.

No `status.json`, no `daemon.log`, no curve/telemetry file, no fsync.  The
unit suppresses stdout/stderr; only the HTTP counters are operational
diagnostics.

The daemon needs the micom whitelist helper because its cached-frame poll
calls `AskCANMMCANMicomReq`.  The package manifest uses the existing
hash-pinned `vendor-copy` system change to copy the unit's own
`/usr/bin/dbus-send` to the package's `bin/CANService`; no vendor bytes are
committed.

The legacy USB path (`packages/battery/scripts/build_payload.sh`) is
deprecated for new installs (see `docs/38-installation-and-migration.md`); it
also builds `power-telemetryd`, copies it to `/rw_data/battery/power-telemetryd`
and rebases the shared unit onto that path plus
`/rw_data/battery/bin/CANService`. It enables/starts it before
`battery-daemon.service`, and `run_stuff_restore.sh` removes the legacy unit
only when its ExecStart names `/rw_data/battery/power-telemetryd` (a managed
package unit is left alone). The legacy installer refuses a manager-owned unit,
requires fresh payload-matched daemon processes and a successful UI restart,
and fails on systemctl/UI errors; restore reports `services=FAIL` rather than
masking a service failure. Keep the restore path for existing legacy installs;
the combined USB path is WIP until car-tested.

## 5. Package and tests

- Package `power-telemetry` (`runtime`, scope `package`), service
  `power-telemetryd.service`, binary `power-telemetryd`.
- Provides `scourge.power-telemetry@1`; `battery` 2.0.0 and `abrp` 0.1.1
  require it.  Install order is `power-telemetry`, then `battery` and/or
  `abrp`; the manager refuses planning a consumer before the provider receipt
  exists and refuses removing the provider while a consumer is installed.
  `battery` 2.0.0 gates Start and `/status ok` on fresh feed telemetry
  (`feed_missing`, `feed_stale` or `invalid` via `telemetry_reason` /
  `blocked_reason`) while keeping Stop available; the only car-validated
  battery behaviour is the 2026-12-08 preheat run in READY/gear 5 (0x2AD 0x10,
  18→21 °C). Battery 1.0.2 is offline/VM-only and was not deployed or
  car-validated; 2.0.0 has only its 2026-12-16 deployment smoke.  Do not mix the legacy USB battery install with
  managed packages on the same unit without restoring the legacy install first
  (both own the `/etc/systemd/system/power-telemetryd.service` name). The
  legacy USB install route is deprecated for new installs; see
  `docs/38-installation-and-migration.md` and retain the legacy restore
  scripts for existing installs. The legacy installer preserves manager-owned
  units, requires fresh payload-matched daemon processes, and fails on
  systemctl/UI failures; restore reports `services=FAIL` instead of masking a
  disable/removal/reload failure.
- `packages/power-telemetry/tests/test_decode.c`: host decode/GPS test
  (passes on the builder, including minimum-DLC and non-finite/out-of-range
  DMS/GPS rejection).
- `packages/power-telemetry/tests/test_feed.py`: vcan/VM feed + HTTP test
  (skips cleanly when vcan is unavailable).
- `packages/power-telemetry/scripts/build_bundle.sh` produces
  `out/bundle/power-telemetry/{manifest.json,payload/}`.

Validation matrix:

| Check | State |
|---|---|
| CAN/GPS decoders host test | offline pass (includes minimum-DLC and finite/range checks, 2026-12-22) |
| Feed/HTTP vcan integration | pass in isolated netns `vcan0` (2026-12-16) |
| Battery 2.0 feed consumer regression | `packages/battery/tests/test_daemon.py` pass in isolated netns with `power-telemetryd`, including Start refusal/zero-TX/recovery under missing/stale/invalid telemetry |
| Manager plan/apply (schema/dependency/vendor pin) | offline scratch-state plan + apply pass against built bundle; reverse-dependency remove guard blocks removal of the provider |
| On-car service + battery 2.0 split | WIP — `power-telemetry` 0.1.0 and `battery` 2.0.0 deployed 2026-12-16 with basic live status/feed smoke checks only; formal on-car split validation pending; later 2026-12-22 source hardening is offline/vcan-only, exact rebuilt artifacts not recorded on car |
| Max temp / HV fields from head unit | confirmed unavailable (2026-12-15 tests) |
| WiCAN OBD `220101` read | external reference only; not polled here |
