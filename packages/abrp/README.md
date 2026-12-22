# ABRP Telemetry Forwarder

`abrp` is a headless daemon that consumes the `power-telemetry` feed and posts
telemetry points to A Better Routeplanner's bulk API.  Healthy operation keeps
points in memory; backpressure/outage spills append-only fixed segments under
`/log_data/scourge/abrp/spool` (default cap **25 MiB**); recovery drains
oldest-first at ≤10 points per POST.  No daemon log is written.  The owner
config stays at `/rw_data/abrp/config.json`; the offline spool and coverage
metrics default to the `/log_data` partition, not `/rw_data`.

- Config: `/rw_data/abrp/config.json`, mode `0600`
  (see `artifacts/config.example.json` and `--check-config`).
- Status/coverage: `127.0.0.1:8099/status` and `/health` (includes effective `paths` and `spool_max_bytes`).
- Default driving cadence: **3 s**; charging 60 s; parked 24 h; state changes
  emit immediately.
- Requires `scourge.power-telemetry@1`.

Credentials are never committed or printed.

## Status

WIP / offline-validated and deployed to the owner's car as 0.1.1.  0.1.0
was live-verified against the real ABRP endpoint; 0.1.1's storage/version
and boot-fix service checks are on-car evidence, with the owner confirming
on 2026-12-22 that the deployed forwarder works properly after boot; full
car-validation sign-off is still pending. The 2026-12-22 source hardening
(sample-timestamp freshness, non-finite field filtering and one bounded 8 s
TLS deadline) is offline/host-tested only; the exact rebuilt manifest is not
recorded as car-deployed.  The package is not installed by this document.  See
[`docs/36-abrp-forwarder.md`](../../docs/36-abrp-forwarder.md)
for the API contract, buffer state machine, coverage definition, security and
validation status, and `docs/38-installation-and-migration.md` for the
manager-first install/migration flow.

## Build and test

```sh
# THIRD_PARTY_DIR points at the builder's gitignored third_party tree
THIRD_PARTY_DIR=/path/to/third_party sh scripts/build_bundle.sh
python3 tests/test_forwarder.py
```

The binary is Rust static-musl (`app/Cargo.toml`, no external crates).
