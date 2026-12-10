# AirPlay schema-2 package scaffolding (WIP, draft)

**Status: offline-validated scaffolding. Manager 0.9.0 supports the schema-2
plan/apply/remove path. Both bundles produce a successful `plan` (package-UI
and unsigned-smoke hard warnings; the owner bundle adds the
`airplay-owner-override` hard/H1), and the temp-FS lifecycle tests exercise
apply, default Off, the owner H1 gate, removal and rollback over the real
bundles (`tools/vm/tests/test_airplay_package_lifecycle.py`, 3 tests, fake
systemctl). Runtime service control is implemented:
`POST /service` is receipt-authoritative, requires `approve:true`, gates Start
on Park/verify, allows Stop with the receipt/guard/systemd, and bounds the
action. The adapter contract is covered offline by the 15-test Qt 6 fixture
suite, and the P3c real manager-registry gate (1 test / 6 QML) runs over the
packaged AirPlay QML; the vendor Qt 5 host is unproven. Nothing here is
car-validated; do not deploy these bundles to a vehicle as a finished
package.** The normal legacy USB lane remains
`packages/airplay/scripts/build_payload.sh` until the package-platform
workstream validates car install/rollback, signing and UI hosting.

This directory holds the source manifests, config examples, and variant-specific
notices used by `scripts/build_scpkg.py`. The script produces
two schema-2 `.scpkg` bundles:

| Bundle | id | Policy | Safety |
|---|---|---|---|
| `airplay-<version>.scpkg` | `airplay` | `video_policy=park_only` | Default, fail-closed |
| `airplay-owner-override-<version>.scpkg` | `airplay-owner-override` | `video_policy=always` | **UNSAFE** owner override |

The normal package has lineage `scourge.airplay`; the unsafe variant has
lineage `scourge.airplay.owner-override`, its own id, adapter paths, unit and
`/rw_data/airplay-owner-override` data. They declare a hard conflict with each
other, so only one can be installed at a time. The owner bundle declares
`provides: airplay.owner-override@1` and a hard conflict with
`airplay.park-only@1`; the platform classifies that capability as the
`airplay-owner-override` hard/H1 warning, and the package does not
self-certify it.

## Schema note

The manifests follow the schema-2 shape accepted by the manager on main:
`lineage`, `class`, `scope`, `ui.tiles`, `relations`, `system_changes`,
service activation, `data`, and validation facets. They intentionally do
**not** carry draft-only keys such as `schema_status`/`_schema_note`, a
schema-1 compatibility bridge, `install.sh`, or `manifest.md5`.

If the Phase 1B planner needs a different encoding, update the two manifests
and `tests/test_scpkg.py` together; do not add a bridge.

## Install layout declared by both variants

```
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/assets/airplay_icon_{n,d}.png
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml
/app/share/scourge/packages/airplay/bin/airplay-receiver
/app/share/scourge/packages/airplay/bin/airplay-helper
/app/share/scourge/packages/airplay/bin/airplay-audio          (optional until built)
/app/share/scourge/packages/airplay/airplay.json.example
/app/share/scourge/packages/airplay/licenses/THIRD_PARTY_NOTICES.md
/etc/systemd/system/airplay-receiver.service

# separate owner-override bundle
/app/share/AppHomeScreen/qml_eco3.0/.../scourge-packages/airplay-owner-override/...
/app/share/scourge/packages/airplay-owner-override/bin/...
/app/share/scourge/packages/airplay-owner-override/airplay.json.example
/etc/systemd/system/airplay-owner-override.service
/rw_data/airplay-owner-override/
```

`/rw_data/airplay` is preserved and never removed by the package. The normal
receiver seeds `/rw_data/airplay/config.json` on first start; the package
installs a reference `airplay.json.example` and never overwrites an existing
owner config.

The owner-override service passes
`--config /rw_data/airplay-owner-override/config.json`. On first start that
variant seeds its own config with `video_policy=always`, its own helper paths
and its own data directory; the installed marker, not editable JSON, selects
the variant. It never reads the normal `/rw_data/airplay` tree.

The adapter tile has no fixed geometry and exposes `activated()`/`clicked()`
plus `qmlGeneration`, matching the manifest `ui.tiles[].qml_generation` (1 in
both bundles). The page is
passive under the platform host (`qmlGeneration`, `entry`, `pageHost`,
`closeRequested`) and keeps standalone `open()`/`close()` for the legacy
bootstrap. It reads `http_bind` and `data_dir` from the installed
`airplay.json.example`, so the QML does not embed port 8096 or a variant data
path.

The systemd unit has no `[Install]` section, no `Wants=carplay_mdnsd.service`,
and no `Restart=always`. The manifest declares `enable:false`, omits `start`
and sets `runtime_control:true`; default Off is therefore an
install-without-start state, and runtime Start does not enable the unit. The
page calls the manager's receipt-authoritative `/service` with `approve:true`;
Start requires the stored grant and a fresh Park/verify decision, Stop is not
Park-gated but still requires the receipt/guard/systemd, and the action is
bounded. Both manifests also declare
their listeners as `services[].listen` requests: `tcp/127.0.0.1:8096` loopback
and `tcp/7100` on `wlan0` at LAN scope. The declaration is a request only; the
manager's own net policy enforces it (`docs/28`). The package does not patch
the shared HomeScreen QML;
the adapter host owns tile placement and the page Loader. The legacy USB
installer keeps its own `artifacts/systemd/airplay-receiver.legacy.service`
copy so its `/rw_data` layout and enable-at-boot behaviour are not changed by
this package unit. The owner-override package uses its own package, adapter,
unit and `/rw_data/airplay-owner-override` paths.

## Build

```sh
# signed: owner-supplied Ed25519 private key, never committed
SCOURGE_SIGNING_KEY=/path/to/owner-ed25519.pem \
    python3 packages/airplay/scripts/build_scpkg.py

# or explicitly; --key-id names the trust-store key (default airplay-local)
python3 packages/airplay/scripts/build_scpkg.py \
    --key /path/to/key.pem --key-id owner-airplay

# local smoke only: no signature, bundle is marked unsigned and not installable
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned --no-build
```

Outputs go to `packages/airplay/out/scpkg/` (gitignored):
`<id>-<version>.scpkg` plus a `.sha256` sidecar. Each archive contains
`manifest.json`, `payload/`, and, when signed, `manifest.sig`. The Ed25519
signature covers the exact bytes of `manifest.json`; there is no committed key
or trust root here.

`--no-build` reuses existing `build/airplay-receiver`,
`build/airplay-helper`, and (if present) `build/airplay-audio`. The
`AIRPLAY_RECEIVER_BIN`, `AIRPLAY_HELPER_BIN`, and `AIRPLAY_AUDIO_BIN`
environment variables override those paths for tests.

## Test

```sh
python3 packages/airplay/tests/test_scpkg.py
```

The 23 checks build both variants unsigned with fake binaries and check the
manifest shape, destination paths, service semantics, config policy, variant
relations, absence of legacy installer files/references, archive layout, and
an ephemeral Ed25519 signature round trip.

## Known blockers

- Manager 0.9.0 plans, applies and removes the package and provides
  receipt-authoritative `/service` Start/Stop with `approve:true`, Start
  Park/verify, Stop receipt/guard/systemd and a bounded deadline. Apply/remove,
  default Off, the owner H1 gate and rollback are exercised offline in a temp
  FS with fake systemctl; car apply/rollback, real systemd and trust-store key
  distribution remain deliverables.
- The adapter spike is on main; the offline Qt 6 adapter host (15 tests) and
  real manager registry (1 test / 6 QML) pass, but the vendor Qt 5 adapter and
  car remain unproven.
- The owner override is platform-classified hard/H1 and needs `--confirm-h1`
  at apply. It stays WIP for car evidence and owner-override car
  classification; do not install it as a finished package.
- The page reads the receiver HTTP bind from the package config
  (`http_bind`, 8096); the manager `/service` endpoint is 8094 and is not
  embedded in the page config.
- No car evidence exists for the adapter tile/page, service runtime control, or
  the owner override. Keep this work WIP.
