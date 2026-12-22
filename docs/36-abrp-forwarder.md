# 36 — ABRP forwarder: config, cadence and offline buffering

TARGET: Ioniq 5 Gen5W_L (EU, firmware `NE_E.EUR.S5W_L.001.001.260128`).

**Status: WIP — offline-validated and deployed to the owner's car; 0.1.0
was live-verified against the real ABRP endpoint on 2026-12-16, and 0.1.1
(log_data spool/metrics defaults, 25 MiB cap, boot ordering after
power-telemetryd) was deployed and live-checked on 2026-12-16.  The unit's
`After=multi-user.target power-telemetryd.service` ordering and missing
`ConditionPathExists` fix the systemd 225 boot cycle; the reordered service
was reinstalled and verified active/enabled on 2026-12-18, and the owner
confirmed on 2026-12-22 that the deployed forwarder works properly after
boot.  It consumes the `power-telemetry` feed documented in docs/35. The
2026-12-22 source hardening (sample-timestamp freshness, non-finite field
filtering and one bounded TLS deadline) is offline/host-tested only; the exact
rebuilt manifest is not recorded as car-deployed. For the manager-first
install/migration flow see `docs/38-installation-and-migration.md`.

## 1. What it sends

The forwarder posts ABRP telemetry to:

```text
POST https://api.iternio.com/1/tlm/bulk?api_key=<API_KEY>
Content-Type: application/json
{"data":[{"token":"<USER_TOKEN>","tlm_list":[{"utc":...,...}, ...]}]}
```

- At most 10 points per bulk POST.  A batch succeeds only on HTTP 200 with
  a JSON body whose `"status"` is `"ok"`; otherwise the batch stays queued
  and is retried with exponential backoff (1 s doubling to 30 s).
- `utc` is the only required field per point.  Missing fields are omitted
  rather than sent as zero; ABRP carries forward previously known values.
  `is_charging` is sent only from the charge bit / charging state, never from
  power sign.
- The live fields available from the head unit are: `speed`, `soc`, `lat`,
  `lon`, `elevation`, `heading`, `batt_temp` (minimum cell temperature),
  `ext_temp`, `is_charging`, `is_parked`, and optional `car_model`.
- `voltage`, `current` and signed net `power` are only present if a feed
  producer provides HV data (`PT_VALID_HV`).  The head-unit
  `power-telemetryd` never sets that bit, so this forwarder does **not**
  fabricate them or send `0x30E` DC charge power as net pack power.  ABRP
  `power` is signed HV pack-terminal power (positive discharge, negative
  regen/charging), not motor/drivetrain power: the head-unit motor-power
  signal (`0x253`, docs/35 §2.2) is deliberately not sent because it excludes
  HVAC/DC-DC/auxiliary loads and conversion losses.  These fields require an
  OBD2/WiCAN source as described in docs/35 §3.
- `batt_temp` currently uses the minimum cell temperature (`batt_min_c`);
  maximum cell temperature is exposed in the feed/status for a future
  consumer but is not sent by the head-unit-only path.

## 2. Configuration and credentials

MVP configuration is a file plus CLI; a QML settings page is intentionally
deferred until after an on-car run.

- Live file: `/rw_data/abrp/config.json`, mode **0600**.  Create the directory
  and install the owner-prepared file directly (never echo credentials):

  ```sh
  install -d -m 0700 /rw_data/abrp
  install -m 0600 /path/to/abrp.local /rw_data/abrp/config.json
  ```
- Example: `packages/abrp/artifacts/config.example.json` (installed as
  `/app/share/scourge/packages/abrp/config.example.json`).
- Required strings: `api_key` (free ABRP Telemetry API key) and `user_token`
  (per-vehicle token from ABRP phone app → car settings → Edit Car Connection
  Details → Generic → Link).
- Optional strings: `car_model` (leave empty until confirmed; the 2022
  long-range RWD pack is 72.6 kWh), `api_url`
  (default is the ABRP bulk endpoint; test/mocking may point to a local HTTP
  URL), `feed_socket` (default `/run/power-telemetry/feed.sock`), `spool_dir`
  (default `/log_data/scourge/abrp/spool`), `metrics_path` (default
  `/log_data/scourge/abrp/metrics.json`).  Only the owner config lives under
  `/rw_data/abrp`; offline spool segments and coverage metrics go to the
  `/log_data` partition.
- Optional tuning numbers: `cadence_driving_ms` (default **3000**),
  `cadence_charging_ms` (60000), `cadence_parked_ms` (86400000),
  `memory_max_points` (600, max 1024), `spool_max_bytes` (default **25 MiB**),
  `segment_bytes` (16 KiB), `status_port` (8099).
- The config parser requires exactly mode `0600` (no group/other bits, regular
file not symlink), rejects trailing garbage and restricts `api_url` to valid
host/path characters. `abrp-forwarder --config PATH --check-config` prints only
  `config=ok api_key=present user_token=present car_model=present|absent`
  and the mode error without ever printing key/token values.  Files with
  group/other permission bits are rejected.
- The unit runs as root in the package install context; no credentials are
  placed in the manifest, binary, repository or logs.

## 3. Cadence and sampling

The feed runs at 1 Hz, and every value is at most about 2 s stale (see
docs/35 §2).  ABRP live cadence is **3 s while driving**, leaving headroom
above the source freshness bound.  Additional points are sent immediately on
mode transitions (driving ↔ charging ↔ parked) and every 60 s while charging
or 24 h while parked when nothing changes.

The feed is consumed continuously; the forwarder has no input read timers of
its own beyond the 3 s driving slot clock. A record is fresh only when it was
received within 4.5 s **and** its own sample `utc_ms` is within 4.5 s of the
current UTC (missing, future-beyond-5-s-skew or absurdly old timestamps are
not fresh). So a recently received but stale/replayed sample cannot drive a
slot. If the feed is missing or stale for more than 4.5 s, the mode becomes
`other`; driving coverage is counted from the last valid speed sample and
missing points are not fabricated. A slow or stalled POST never replays one
feed sample as duplicate points: missed driving slots stay as missed coverage
and at most one point is collected from the latest new feed sample. Non-finite
numeric fields are omitted from a point rather than emitted as invalid JSON.

## 4. Buffer state machine and SSD behaviour

| Condition | Behaviour |
|---|---|
| Online, healthy | One point POST as soon as a driving slot/state event is due. Points are held only in a small in-memory queue; **no telemetry data is written to disk**. |
| Backpressure / HTTP error / network outage | Failed batches stay queued. Memory accepts up to `memory_max_points`; when that high-water mark is reached the oldest point is appended to a spool segment. No overlapping POSTs; exponential backoff 1→30 s. |
| Memory full / long outage | Append-only fixed-record segments under `spool_dir` (`seg-<seq>.bin`, 16 KiB rotation). Files are only appended sequentially and synced on rotation; no in-place rewrite and no per-record fsync. |
| Recovery | Drain spool oldest-first, at most 10 points per bulk POST, then resume normal live points. A fully acknowledged segment is unlinked; partial acknowledgement advances an in-memory read offset. A crash can replay at most the current segment, which is bounded by design. |
| Spool cap | Default 25 MiB (`25 * 1024 * 1024` bytes). Above `spool_max_bytes` oldest segments are unlinked and counted in `points_dropped`; `/log_data/scourge/abrp/spool` is kept bounded. |

On restart, a partially written trailing record (for example a crash mid-write)
is ignored when the segment is drained, so it cannot wedge the queue; corrupt
segments are skipped.  Spool directory and files are created lazily only when spilling starts.  A
single atomic `metrics.json` rewrite happens when a driving session ends
(and at clean shutdown), not for every point; during long non-driving
periods it is refreshed at most every five minutes.  There is no daemon log;
errors are kept in a bounded in-memory string and exposed in `/status`.

## 5. Coverage metric

Driving slots are 3 s intervals emitted while the latest fresh feed speed is
≥ 3 km/h:

- `driving_slots` — slots counted while driving;
- `collected_slots` — slots for which a point with useful telemetry was
  produced from the feed;
- `submitted_slots` — collected slots whose bulk POST received HTTP 200 and
  `"status":"ok"`.

`collected_pct = 100 * collected_slots / driving_slots` and
`submitted_pct = 100 * submitted_slots / driving_slots` are exposed in
`GET /status` on loopback `127.0.0.1:8099`, alongside queue depth, spool
bytes/spills (`spool_max_bytes` defaults to 26214400), effective paths, bytes
sent, last success UTC, last error, feed age and mode.  Metrics are persisted
across restarts in `/log_data/scourge/abrp/metrics.json`; a crash between an
ABRP acknowledgement and the next metrics write can slightly under-report,
while replay after a crash can re-send and re-count the current segment
(bounded by the segment size).

## 6. Transport

- HTTPS uses the unit's existing `/usr/bin/openssl s_client -quiet` with SNI,
  hostname verification (`-verify_hostname`), `-verify_return_error` and the
  system CA file.  No vendor key material is shipped.  This keeps the
  forwarder a single static-musl Rust binary with no new runtime crates.
- HTTP is supported only for local mock testing (IPv4 literal host).
- Every request uses `Connection: close`; responses are capped at 64 KiB.
  One end-to-end 8 s deadline covers the stdin write, stdout read and the
  child-process wait; a timeout kills and reaps the helper instead of
  blocking forever.

## 7. Package, build and tests

- Package `abrp` (`runtime`, scope `package`, version 0.1.1), service
  `abrp-forwarder.service` (enabled; `WantedBy=multi-user.target` with
  `After=multi-user.target power-telemetryd.service`, which avoids the
  systemd 225 ordering cycle where the implicit `Before=multi-user.target`
  formed a loop through `power-telemetryd`'s `After=multi-user.target`), no
  `ConditionPathExists`, binary `abrp-forwarder` (Rust 1.100.0 static musl,
  std only).
- Requires `scourge.power-telemetry@1`; data directory `/rw_data/abrp`.
- Build: `THIRD_PARTY_DIR=/path/to/third_party sh packages/abrp/scripts/build_bundle.sh`
  (uses the pinned builder toolchain in gitignored `third_party/rust/`).
- Host test: `python3 packages/abrp/tests/test_forwarder.py` runs a mock
  Unix feed and mock HTTP server; covers live direct path/no spool writes,
  outage spill/segment rotation/drain with ≤10 points per POST, parked
  transition and metrics persistence, config permission/secret-output checks,
  sample-timestamp freshness, non-finite field filtering and bounded TLS
  write/child-wait deadlines.

Validation matrix:

| Check | State |
|---|---|
| Mock feed + mock ABRP HTTP tests | offline pass |
| End-to-end power-telemetry -> ABRP mock HTTP | pass in isolated netns `vcan0` (2026-12-16) |
| Manager plan/apply + dependency check | offline pass: missing-capability block, scratch apply with `power-telemetry` installed, and reverse-dependency removal guard verified |
| Config check against owner's local file | pass (key/token/car_model present; values not printed) |
| On-car feed + ABRP account | live-verified 2026-12-16 on the owner's car: 100% driving coverage, 0 failed points, real ABRP `/1/tlm/bulk` accepted |
| TLS with real ABRP endpoint | pass on the car (`openssl s_client` + CA verification); last successful send observed 2026-12-16T20:42:40Z |
| 0.1.1 /log_data spool + 25 MiB cap | deployed to the car 2026-12-16; `/status` reports `/log_data/scourge/abrp/{spool,metrics.json}` and `spool_max_bytes=26214400`; metrics migrated and `/rw_data/abrp` holds only `config.json` |
| 0.1.1 boot ordering / on-car operation | active/enabled after boot verified 2026-12-18; owner-confirmed working properly 2026-12-22 |
| 2026-12-22 freshness/TLS/field-filter hardening | host tests pass offline; each emitted field is filtered for finiteness and one 8 s TLS deadline bounds all phases; exact rebuilt manifest not recorded as car-deployed |
