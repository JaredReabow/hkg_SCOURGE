# AirPlay schema-2 package scaffolding (WIP, draft)

**Status: WIP / offline-validated, with a 2026-12-16 parked-car bench session
on the normal bundle (owner observation; test package removed). Manager 0.9.0
supports the schema-2 plan/apply/remove path. Both bundles produce a successful
`plan` (the normal bundle has the unsigned-smoke hard/H1 and soft warnings; the
owner bundle adds package-UI hard and the `airplay-owner-override` hard/H1),
and the temp-FS lifecycle tests exercise apply, default Off, the owner H1 gate,
removal and rollback over the real bundles
(`tools/vm/tests/test_airplay_package_lifecycle.py`, 3 tests, fake systemctl).
Runtime service control is implemented: `POST /service` is
receipt-authoritative, requires `approve:true`, allows Stop with the
receipt/guard/systemd, and bounds the action; `airplay` and
`airplay-owner-override` are exempt from the manager's fresh Park/verify Start
gate (other package Starts remain Park-gated; Stop is not Park-gated). This
exemption is actual runtime behavior, not permission for in-motion use: keep
installs/tests parked and off-road and never enable or use AirPlay while
driving. The main `airplay` bundle registers no
standalone HomeScreen tile: its page is the AirPlay tab provider for the split
Networking host (`ui.tiles: []`, page `embedded` property) and its receiver is
UxPlay 1.73.7 under the first-party `airplay-supervisor` with an exact TCP/UDP
7100-7102 firewall script. The owner-override bundle keeps the historical Rust
receiver and its standalone tile. The adapter contract is covered offline by
the 15-test offline adapter-spike suite, the 17-check production adapter gate
and the 19-check packaged AirPlay page/tile suite; the real manager registry
test covers main's Tweaks/Battery/Reboot packages, not AirPlay; the vendor Qt 5
host is unproven. The page requires live HTTP status (a cached mirror never
promotes a cold page to On) and requires positive Off/stopped evidence for Stop
(20 s timeout; XHR status 0/network errors and `ok:false` are not
confirmation); Streaming requires media progress. The follow-up foreground,
return-Home, rotation and audio fixes from the 2026-12-16 session are
offline-validated only and need a car re-test; audio remains honestly
unasserted (no audible car audio was heard). Do not deploy these bundles to a
vehicle as a finished package.** The legacy USB lane (`build_payload.sh`) is
deprecated for new installs and retained for old builds/recovery; see
`docs/38-installation-and-migration.md` for the manager-first installation and
migration flow.

This directory holds the source manifests, config examples, and variant-specific
notices used by `scripts/build_scpkg.py`. The script produces
two schema-2 `.scpkg` bundles:

| Bundle | id | Policy | Safety |
|---|---|---|---|
| `airplay-<version>.scpkg` | `airplay` | ungated (`always`) | Default Off at boot; UxPlay + supervisor; Networking tab |
| `airplay-owner-override-<version>.scpkg` | `airplay-owner-override` | ungated (`always`) | legacy Rust receiver variant; **UNSAFE** historical classification; standalone tile |

The normal package has lineage `scourge.airplay`; the unsupported owner variant
has lineage `scourge.airplay.owner-override`, its own id, adapter paths, unit
and `/rw_data/airplay-owner-override` data. They declare a hard conflict with
each other, so only one can be installed at a time. The owner bundle declares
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

The normal manifest declares `"ui": {"tiles": []}` and is loaded as the
`airplay` tab by the Networking host's fixed catalog; it does not add a
`ui.contributions` or `ui.tabs` field. The owner-override manifest keeps its
one standalone tile with `qml_generation: 1`.

If the Phase 1B planner needs a different encoding, update the two manifests
and `tests/test_scpkg.py` together; do not add a bridge.

## Install layout declared by the normal variant

```
/app/share/scourge/packages/airplay/bin/airplay-receiver       (UxPlay 1.73.7)
/app/share/scourge/packages/airplay/bin/airplay-supervisor     (first-party)
/app/share/scourge/packages/airplay/bin/airplay-firewall.sh    (exact 7100-7102 rules)
/app/share/scourge/packages/airplay/bin/airplay-helper
/app/share/scourge/packages/airplay/bin/airplay-audio          (optional until built)
/app/share/scourge/packages/airplay/airplay.json.example
/app/share/scourge/packages/airplay/licenses/THIRD_PARTY_NOTICES.md
/app/share/scourge/packages/airplay/licenses/uxplay-LICENSE.txt
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/assets/airplay_icon_{n,d}.png
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml
/etc/systemd/system/airplay-receiver.service
/rw_data/airplay/

# separate owner-override bundle (historical Rust receiver + standalone tile)
/app/share/AppHomeScreen/qml_eco3.0/.../scourge-packages/airplay-owner-override/...
/app/share/scourge/packages/airplay-owner-override/bin/...
/app/share/scourge/packages/airplay-owner-override/airplay.json.example
/app/share/scourge/packages/airplay-owner-override/licenses/...
/etc/systemd/system/airplay-owner-override.service
/rw_data/airplay-owner-override/
```

The main bundle ships `Tile.qml` and its assets as part of the shared adapter
contract fixtures, but the manifest registers no tile (`ui.tiles: []`), so no
standalone HomeScreen tile appears; its `Page.qml` is the Networking AirPlay
tab (rightmost after SSH). The owner-override bundle keeps the standalone tile.

`/rw_data/airplay` is preserved and never removed by the package. The normal
receiver seeds `/rw_data/airplay/config.json` on first start; the package
installs a reference `airplay.json.example` and never overwrites an existing
owner config. The normal package's supervisor reads an optional
`/rw_data/airplay/pin` (exactly four digits) and passes it to UxPlay as `-pin`
for legacy-raw senders such as the test `tvpipe`; iPhone pair-setup needs no
PIN.

The owner-override service passes
`--config /rw_data/airplay-owner-override/config.json`. On first start that
variant seeds its own config with `video_policy=always`, its own helper paths
and its own data directory; the installed marker, not editable JSON, selects
the variant. It never reads the normal `/rw_data/airplay` tree.

The adapter tile follows the contract: no fixed geometry, exposes
`activated()`/`clicked()` plus `qmlGeneration`, matching the manifest
`ui.tiles[].qml_generation` (1 in both source manifests, though the normal
manifest registers no tile). The page exposes `qmlGeneration`, `entry`,
`pageHost`, `closeRequested` and `embedded`; the Networking host sets
`embedded=true`, width and height and owns the tab strip/title/chrome, while
the owner tile host uses `pageHost`. Standalone `open()`/`close()` remain for
legacy previews. It reads `http_bind` and `data_dir` from the installed
`airplay.json.example`, so the QML does not embed port 8096 or a variant data
path.

The normal systemd unit has no `[Install]` section, no
`Wants=carplay_mdnsd.service`, and no `Restart=always`; it only orders
`After=` the vendor `carplay_mdnsd.service`. The manifest declares
`enable:false`, omits `start` and sets `runtime_control:true`; default Off is
therefore an install-without-start state, and runtime Start does not enable
the unit. While Off there is no AirPlay process, listener, firewall rule or
mDNS/WiFi-mode change at boot. `ExecStartPre`/`ExecStopPost` run
`airplay-firewall.sh start|stop` to open/remove exactly TCP/UDP 7100-7102 on
`wlan0`; the vendor `mdnsd` (UDP 5353) is untouched. The page calls the
manager's receipt-authoritative `/service` with `approve:true`; Start requires
the stored grant (`airplay`/`airplay-owner-override` only are exempt from the
fresh Park check; safe use remains parked/off-road and never while driving),
Stop still requires the receipt/guard/systemd, and the action is bounded. Both manifests
declare their listeners as `services[].listen` requests: the normal package
loopback `tcp/127.0.0.1:8096` (supervisor) plus TCP/UDP 7100-7102 on `wlan0`
(UxPlay receiver), the owner override loopback `tcp/127.0.0.1:8096` plus
`tcp/7100` on `wlan0`. The declaration is a request only; the manager's net
policy enforces it (`docs/28`), requires every declared grant port and keeps
the supervisor's 8096 row loopback-only. The package does not patch the shared
HomeScreen QML; the adapter host owns tile placement and the Networking host
owns the page Loader. The legacy USB installer keeps its own
`artifacts/systemd/airplay-receiver.legacy.service` copy so its `/rw_data`
layout and enable-at-boot behaviour are not changed by this package unit. The
owner-override package uses its own package, adapter, unit and
`/rw_data/airplay-owner-override` paths.

## Runtime path (2026-12-16 fixes)

The main `airplay-supervisor` owns UxPlay and a loopback RTP proxy
(`127.0.0.1:5000` ingest, `127.0.0.1:5001` display). The vendor `gst-launch-1.0`
display child runs only while an AirPlay client is connected. It is raised with
`airplay-helper fg <surface>` (which calls `iwm_request_fg(-1, surface)`); on
disconnect/stop the supervisor restores `AppHomeScreen` through
`airplay-helper home AppHomeScreen`. The proxy buffers RTP from the latest SPS,
restarts the display child on SPS/rotation change or a 2.5 s stream stall, and
replays the buffered packets to the fresh child. UxPlay runs with `-vsync no`
so its `alsasink device=media_mixer` uses `sync=false`. These fixes are
offline-validated (Rust unit tests, helper rebuild, QML/package suites) and need
the next car session to confirm video rotation and audible audio. See
`docs/CAR-SESSION-20261216.md`.

## Build

```sh
# pinned UxPlay 1.73.7 (container runtime; fetches into gitignored third_party/)
bash packages/airplay/scripts/build_uxplay.sh

# static-musl supervisor + owner-override Rust receiver
bash packages/airplay/scripts/build_rust.sh --fetch

# helper (vendor rootfs)
SCOURGE_ROOTFS=/path/to/work/rootfs bash packages/airplay/scripts/build_helper.sh

# signed: owner-supplied Ed25519 private key, never committed
SCOURGE_SIGNING_KEY=/path/to/owner-ed25519.pem \
    python3 packages/airplay/scripts/build_scpkg.py

# or explicitly; --key-id names the trust-store key (default airplay-local)
python3 packages/airplay/scripts/build_scpkg.py \
    --key /path/to/key.pem --key-id owner-airplay

# local smoke only: no signature, bundle is marked unsigned and not installable
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned
```

`packages/airplay/scripts/build_scpkg.py` builds missing outputs via
`build_uxplay.sh`, `build_rust.sh` and `build_helper.sh`; `--no-build` reuses
existing `build/uxplay`, `build/airplay-receiver`, `build/airplay-supervisor`
and `build/airplay-helper`. Outputs go to `packages/airplay/out/scpkg/` as
`<id>-<version>.scpkg` plus a `.sha256` sidecar. The archive contains
`manifest.json`, `payload/` and, when signed, `manifest.sig` covering the exact
manifest bytes; no key material is committed.

## Test

```sh
python3 packages/airplay/tests/test_scpkg.py
python3 packages/airplay/tests/test_plan_evidence.py --pkg-bin packages/manager/out/bin/scourge-pkg
bash packages/airplay/tests/test_installer.sh
```

`test_scpkg.py` has 23 checks over the draft manifest shape, destination paths,
variant relations, service semantics, config policy, absence of legacy
installer files/references, archive layout, and an ephemeral Ed25519 round
trip. `test_plan_evidence.py` pins the fixture-payload plan hashes in
`docs/plan-evidence.json`. The supervisor unit tests (14 lib + 14 receiver + 11
supervisor) cover RTP SPS/marker parsing, replay/rotation restart state,
fresh-media/stall evidence and UxPlay/display argument vectors; the packaged
page/control suite has 19 Qt 6 offscreen checks.

## Known blockers

- Manager 0.9.0 plans, applies and removes the package and provides
  receipt-authoritative `/service` Start/Stop with `approve:true`, bounded
  deadline and AirPlay's Start Park-check exemption. Apply/remove, default Off,
  the owner H1 gate and rollback are exercised offline in a temp FS with fake
  systemctl; car install/removal was exercised on 2026-12-16 with the normal
  bundle (factory-side remove because the 0.9.0 CLI hit systemd 225's
  `is-active` `unknown` state for an inactive static unit; the current manager
  accepts that unknown answer only for Stop/removal and keeps Start strict).
  Owner bundle car classification and rollback remain pending.
- The offline Qt 6 adapter gates (production 17 checks; separate spike 15)
  and packaged AirPlay page suite pass; the real-registry test covers main's
  Tweaks/Battery/Reboot packages rather than AirPlay; vendor Qt 5.4 adapter
  evidence remains pending.
- The owner override is platform-classified hard/H1 and needs `--confirm-h1`
  at apply. It stays WIP for car evidence and owner-override car
  classification; do not install it as a finished package.
- The page reads the receiver HTTP bind from the package config
  (`http_bind`, 8096); the manager `/service` endpoint is 8094 and is not
  embedded in the page config.
- The follow-up foreground, return-Home, rotation and audio fixes have not been re-tested
  on the car; audio remains unasserted, rotation recovery, CarPlay coexistence
  while Off/On, and structured car validation remain open. Keep this work WIP.
