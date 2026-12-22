# AirPlay package (schema-2 draft)

Status: **WIP / offline-validated.** The schema-2 manager is 0.9.0; both
bundles produce a successful `plan` (normal: unsigned-smoke hard/H1 plus soft
missing-car-evidence/validation-not-car; owner: package-UI hard, unsigned-smoke
hard/H1, soft warnings and the `airplay-owner-override` hard/H1
security-reduction warning). The main `airplay` bundle is a page provider for
the split Networking tab (no standalone HomeScreen tile; manifest
`ui.tiles: []`) and runs UxPlay 1.73.7 under the first-party `airplay-supervisor`;
the owner-override bundle keeps the historical Rust receiver, its standalone
tile and legacy classification. Actual runtime behavior after owner order
2026-12-16: Start is not gated on vehicle/Park state, the page has no
Park/policy controls, and config defaults are `video_policy=always`,
`allow_policy_override=true`. This is not permission for in-motion use:
installs/tests remain parked and off-road, and AirPlay must not be used while
driving. A parked-car bench
session on 2026-12-16 exercised the normal package on the car (see
`docs/CAR-SESSION-20261216.md`) and found foreground, return-Home, rotation and
silent-audio failures; follow-up helper/supervisor/UI fixes are
offline-validated only and need a car re-test, while audio remains honestly
unasserted (no audible car audio was heard). Later 2026-12-22 offline fixes
require positive Off/stopped status evidence for Stop (XHR status 0/network
errors and `ok:false` documents are not confirmation; 20 s timeout), require
media progress for Streaming, and have the supervisor report video evidence
only from fresh RTP media on the current connection (non-RTP datagrams dropped,
close on stall/disconnect). Runtime control is
implemented receipt-first:
the page posts `{"id","action","approve":true}` to the manager's loopback
`/service`, Start requires a matching `service_specs` grant, Stop requires the
receipt/guard/systemd, and each action is
bounded to roughly 10 s. Removal refuses a running declared unit and sweeps
stale `*.wants` links. The adapter host and packaged AirPlay page/tile suite are
exercised offline (Qt 6, not vendor Qt 5); the main real manager-registry gate
covers the Tweaks/Battery/Reboot packages rather than AirPlay. A temp-FS
lifecycle test applies and removes the real bundles, checks default Off and
owner H1, and rolls back a failed apply. The car bench session installed,
started, and removed the normal package (owner observation, not a structured
round); the follow-up fixes above are not yet car-validated, and owner
apply/rollback and reboot behavior remain unvalidated. The curated Networking
tab host is offline Qt 6 only as a test gate; the rightmost AirPlay tab was
car-observed.

## Variants

| Bundle | id | Policy | Safety |
|---|---|---|---|
| `airplay-0.1.0.scpkg` | `airplay` | ungated (`always`) | Default Off at boot; park gating removed |
| `airplay-owner-override-0.1.0.scpkg` | `airplay-owner-override` | ungated (`always`) | legacy Rust receiver variant; historical classification retained |

Both variants have class `app`, scope `package` and manager minimum `0.9.0`.
The normal package has lineage `scourge.airplay`; the unsafe variant has
lineage `scourge.airplay.owner-override`, its own id, adapter paths, unit and
`/rw_data/airplay-owner-override` data. Their `relations.conflicts` entries
name each other hard, so only one can be installed at a time. Switching is an
explicit replacement and therefore a manager Hard warning, not a coexistence
case.

The normal bundle registers no standalone HomeScreen tile: its `Page.qml` is
loaded as the rightmost AirPlay tab (after SSH) by the split Networking host
(fixed reviewed catalog, `../airplay/Page.qml`). It ships `airplay-supervisor`, `airplay-firewall.sh`
and the pinned UxPlay 1.73.7 binary as `airplay-receiver`. The owner-override
bundle retains the old Rust receiver and its standalone tile.

The normal package is the default recommendation. The
`airplay-owner-override` package is a security reduction: it declares
`provides: airplay.owner-override@1` and a hard conflict with
`airplay.park-only@1`, and the platform maps that capability to the
`airplay-owner-override` hard/H1 warning with explicit owner consent. The
package does not self-certify or downgrade that warning.

## Default Off and the projection surface

- The package installs `airplay-receiver.service` **disabled and inactive**.
- While Off, no AirPlay process, listener, firewall rule or mDNS/WiFi-mode
  change exists at boot or at install time; the owner explicitly starts it.
- The main unit runs `airplay-supervisor`, which owns the loopback
  `127.0.0.1:8096` `/status` control API and UxPlay. A loopback RTP proxy
  forwards `-vrtp` from `127.0.0.1:5000` to `127.0.0.1:5001`; the separate
  vendor `gst-launch-1.0` display child listens on 5001
  (`mfxdecode live-mode=true ! ... ! mfxsink`, fixed 1920x720) and runs only
  while an AirPlay client is connected. The helper raises surface 4020 with
  `iwm_request_fg(-1, 4020)` and restores `AppHomeScreen` after stop or
  disconnect. On a rotation/SPS change, or when the RTP stream stalls for
  2.5 s, the supervisor restarts the display child and replays packets buffered
  from the latest SPS. UxPlay runs with `-vsync no` (`alsasink sync=false`,
  UxPlay still resamples to 48 kHz S16LE for `media_mixer`). AirPlay has no
  Park gate: none of this consults Battery/vehicle state. On shutdown the
  supervisor removes `status.json` so no cached On/Streaming mirror remains.
  `airplay-firewall.sh start` in `ExecStartPre` opens exactly TCP/UDP 7100-7102
  on `wlan0`, and `ExecStopPost` removes those rules; the vendor `mdnsd` on
  UDP 5353 is never touched and is only ordered after. Optional
  `/rw_data/airplay/pin` (exactly four digits) is passed to UxPlay as `-pin`
  for legacy-raw senders such as the test `tvpipe`; the iPhone pair-setup flow
  needs no PIN.
- There is no `[Install]` section, no `Wants=carplay_mdnsd.service` and no
  `Restart=always`.
- The manifest declares `enable:false`, omits `start` (install without
  starting) and sets `runtime_control:true`. The Networking-hosted page posts
  `{"id","action","approve":true}` to the manager's loopback `/service`; it
  never calls `systemctl`. The route is receipt-authoritative: only the exact
  owned unit is selectable, Start requires the stored grant (AirPlay is exempt
  from the manager's fresh Park check), and Stop still requires the receipt,
  mutation guard and systemd. The manager bounds each action and
  returns 503 `service_start_timeout`/`service_stop_timeout` with "not
  confirmed"; the page currently renders any non-200 (including that 503) as
  "Package manager control unavailable", and its own 20 s bound reports
  "Start/Stop timed out".
- The page keeps unknown/missing receiver state as **Unknown**, never On, and
  reports a missing or refusing `/service` as "Package manager control
  unavailable".
- Start is labelled **On, may interrupt CarPlay**; Stop tears down the receiver,
  firewall rules, mDNS advertisement, helpers, pipelines and the ivi surface,
  then returns Home only after positive Off/stopped status evidence from the
  supervisor. XHR status 0/network errors and `ok:false` status documents are
  not confirmation; a silent or unconfirmed status waits to the 20 s bound and
  reports timeout instead of assuming the receiver stopped.
- Every reboot returns to Off because runtime Start does not enable the unit.
  Removal refuses a running declared unit, stops file-only units, and sweeps
  stale `*.wants` links inside the transaction.
- Park gating is removed in actual runtime behavior: the normal config ships
  `video_policy=always` and `allow_policy_override=true`; the supervisor does
  not consult Battery Park state before starting the display; manager
  `/service` Start skips the fresh Park check for `airplay` and
  `airplay-owner-override` only (other package Starts remain Park-gated; Stop
  is not Park-gated but requires receipt/guard/systemd). Safe use remains
  parked and off-road only; do not enable or use AirPlay while driving. The
  legacy owner-override bundle installs the `UNSAFE-OWNER-OVERRIDE.txt` marker and
  seeds its own `/rw_data/airplay-owner-override/config.json`, helper paths and
  data directory; an existing config is preserved.

## Lifecycle evidence (offline, not car)

`tools/vm/tests/test_airplay_package_lifecycle.py` (3 tests) builds the real
normal and owner bundles with the tracked builder and fake binaries, then runs
the real `scourge-pkg` plan/apply/remove against a throwaway
`SCOURGE_ROOT`/`SCOURGE_FS_ROOT` and a fake `systemctl`:

- normal apply writes the manifest files, keeps the unit disabled and inactive,
  records `runtime_control: true` and does not enable or start it;
- remove drops files, unit, service state and installed receipt but preserves
  `/rw_data/airplay`;
- a reinstall stays Off (the disabled unit represents default Off; no reboot is
  performed);
- the owner bundle refuses without `--confirm-h1`, emits the
  `airplay-owner-override` hard/H1 warning, and succeeds with consent;
- an injected `daemon-reload` failure rolls the apply back with no partial
  files.

This is a temp-FS exercise, not a booted VM and not the car: no car
apply/rollback, reboot or real systemd behavior is exercised. The manager does
not create or record declared data directories in this build (`Installed.data`
is empty); the test pre-creates the data dir to prove preservation, and the
receiver creates `/rw_data/airplay/config.json` on first start. That remains a
platform gap to decide, not a package behavior claim.

## Install layout

```text
/app/share/scourge/packages/airplay/bin/airplay-receiver     (UxPlay 1.73.7, normal)
/app/share/scourge/packages/airplay/bin/airplay-supervisor   (normal)
/app/share/scourge/packages/airplay/bin/airplay-firewall.sh  (normal)
/app/share/scourge/packages/airplay/bin/airplay-helper
/app/share/scourge/packages/airplay/bin/airplay-audio       (when built, owner/helper lane)
/app/share/scourge/packages/airplay/airplay.json.example
/app/share/scourge/packages/airplay/licenses/THIRD_PARTY_NOTICES.md
/app/share/scourge/packages/airplay/licenses/uxplay-LICENSE.txt
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/assets/...
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml
/etc/systemd/system/airplay-receiver.service
/rw_data/airplay/                                      owner data, preserved

The main bundle ships `Tile.qml`/assets in its payload for the adapter
contract fixtures but its manifest `ui.tiles` is empty, so no standalone
HomeScreen tile is registered; the page is the Networking AirPlay tab. The
owner-override package uses its own parallel tree and keeps its standalone
tile:
/app/share/scourge/packages/airplay-owner-override/...
/app/share/AppHomeScreen/qml_eco3.0/{component,HomeScreen}/scourge-packages/airplay-owner-override/...
/etc/systemd/system/airplay-owner-override.service
/rw_data/airplay-owner-override/
```

`/rw_data/airplay` is preserved on remove. The receiver creates
`config.json` on first start; the package ships an `airplay.json.example` under
the package path for reference, never as an overwrite. The package never ships
the legacy USB installer, `patch_advanced.sh`, a shared HomeScreen patch,
vendor libraries or OEM binaries.

## Adapter and networking host

The main `airplay` manifest declares `ui.tiles: []`: it registers no
standalone HomeScreen tile and is instead the `airplay` page provider for the
split Networking host. The owner-override manifest keeps its standalone tile,
which follows the adapter contract: `signal activated()`, `signal clicked()`,
no fixed width/height or absolute position, and `qmlGeneration` equal to the
manifest `ui.tiles[].qml_generation` (both manifests declare `1`, the schema
default). `test_scpkg.py` checks the owner bundle marker against its own
manifest field and checks that the main manifest has no tiles, no
`ui.contributions`, and no `ui.tabs`.

The page exposes `qmlGeneration`, `entry`, `pageHost`, `closeRequested` and
`embedded`; under the Networking host the host sets `embedded=true`, width and
height, owns the tab strip/title/chrome, calls `open()`/`close()`, and connects
`goHome`. In embedded mode the page hides its own title/subtitle and input
shield while keeping its content layout. It retains standalone
`open()`/`close()`/`requested` for direct/legacy previews and the owner tile
host still passes `pageHost`. The status port and data path come from the
installed `airplay.json.example` (`http_bind` and `data_dir`); the QML embeds
neither 8096 nor a variant data path.

The Networking host at
`packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml`
queries `GET /packages`, intersects the installed ids with its reviewed fixed
catalog (WiFi Status/Client/CarPlay AP/SSH sections followed by AirPlay as the
rightmost tab, order 60 after SSH) and loads only `../<catalog-page>/Page.qml`;
a manager response can never supply a QML path. See
`packages/scourge-ui/docs/NETWORKING-APP.md`.

Both manifests declare their listeners to the manager as `services[].listen`
requests: the owner override keeps `tcp/127.0.0.1:8096` loopback plus
`tcp/7100` on `wlan0`; the main package declares loopback `tcp/127.0.0.1:8096`
for `airplay-supervisor` and TCP/UDP 7100-7102 on `wlan0` for the UxPlay
receiver. The declaration is a request only; enforcement is manager-owned
(`docs/28`, where the AirPlay grant is widened to TCP/UDP 7100-7102 and every
declared port in a grant must be covered, with the supervisor row on
`127.0.0.1:8096`). The supervisor/receiver still refuse a non-loopback
`http_bind` and a `POST` without a loopback `Host`.

## Media scope

- Video: the main receiver is UxPlay 1.73.7, which decrypts the mirror stream
  and forwards H.264 over loopback RTP (`-vrtp`) to a separate vendor
  `gst-launch-1.0` process (`mfxdecode live-mode=true ! videoconvert !
  videoscale add-borders=true ! mfxsink`), always fitted/letterboxed into a
  fixed 1920x720 surface; there is no native or stretch mode. The
  owner-override/legacy Rust receiver keeps its own `fdsrc`/helper pipeline.
- Audio: the main path configures UxPlay's `alsasink device=media_mixer` with
  `-vsync no` (`sync=false` after the 2026-12-16 car session found the
  synchronised path silent); the owner-override Rust helper feeds raw AAC-ELD
  through `airplay-audio`. No audible car audio result exists yet (car
  observation: FAIL, silent); `-vsync no` is offline-only and car re-test
  pending, so audio remains honestly unasserted.
- The historical owner-override rust-airplay receiver advertises RAOP `cn=3`
  (AAC-ELD) via its pinned vendored patch; ALAC/audio-only AirPlay is
  unsupported there. UxPlay is the main receiver; ALAC/audio-only, HLS, H.265,
  metadata/artwork, AirPlay 2 multi-room and DRM remain out of scope or WIP.

## Build and sign

```sh
# pinned UxPlay 1.73.7 (container runtime; fetches into gitignored third_party/)
bash packages/airplay/scripts/build_uxplay.sh

# static-musl supervisor + owner-override Rust receiver
bash packages/airplay/scripts/build_rust.sh --fetch

# host check only
python3 packages/airplay/tests/test_scpkg.py

# plan-evidence drift (builds scourge-pkg; needs scripts/00_fetch_rust.sh)
python3 packages/airplay/tests/test_plan_evidence.py --build-manager

# local smoke bundle, no signature (builds missing binaries via the scripts above)
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned

# owner-signed bundle; the key is never committed
SCOURGE_SIGNING_KEY=/path/to/owner-ed25519.pem \
    python3 packages/airplay/scripts/build_scpkg.py
```

`build_uxplay.sh` fetches the pinned UxPlay/OpenSSL/libplist/CMake archives by
sha256 into gitignored `third_party/uxplay/`, builds in the pinned Ubuntu 16.04
(glibc 2.23) container with static OpenSSL 1.1.1w + libplist 2.3.0 and dynamic
vendor GStreamer, applies `patches/0002-uxplay-1.73.7-vendor-build.patch`,
and gates GLIBC <= 2.25, forbidden DT_NEEDED entries and presence of every
DT_NEEDED library in the vendor rootfs (`SCOURGE_ROOTFS`). `build_scpkg.py`
invokes `build_uxplay.sh`, `build_rust.sh` and `build_helper.sh` when their
outputs are absent, and uses `build/uxplay` for the normal receiver,
`build/airplay-receiver` for the owner override, and
`build/airplay-supervisor`; env overrides are `AIRPLAY_RECEIVER_BIN`,
`AIRPLAY_OWNER_RECEIVER_BIN`, `AIRPLAY_SUPERVISOR_BIN`, `AIRPLAY_HELPER_BIN`,
and `AIRPLAY_AUDIO_BIN`.

Outputs are under `packages/airplay/out/scpkg/` (gitignored). The archive
contains `manifest.json`, `payload/` and, when signed, `manifest.sig` over the
exact manifest bytes. `--allow-unsigned` is for local smoke only.

## Legacy installer cleanup

The package does not migrate or overwrite a legacy USB install automatically.
Its unit destination is `/etc/systemd/system/airplay-receiver.service` and every
fresh-install payload entry is `prior: absent`, so an existing legacy unit is a
clean plan-time conflict. The legacy USB install route is deprecated for new
installs; see `docs/38-installation-and-migration.md`. For an existing legacy
install, run the legacy restore first, then apply the package. The
`/rw_data/airplay` owner data is preserved; legacy binaries under
`/rw_data/airplay/bin` must not be left as the executable path. A future
manager adoption path needs an exact inventory and is not in this draft.

## Evidence

- `test_scpkg.py`: 23 checks pass (manifest shape, per-file prior, payload/file
  hashes/modes, distinct variant paths, service/unit, no legacy payload,
  deterministic build, Ed25519 envelope).
- AirPlay Rust unit tests: 14 lib + 14 receiver + 11 supervisor (RTP payload/SPS
  parsing, replay/rotation restart state, UxPlay/display argument vectors
  including `-vsync no` and display port 5001, media-evidence/stall checks). The helper rebuild gate passes;
  the 2026-12-16 car session observations are recorded in
  `docs/CAR-SESSION-20261216.md`.
- Manager tests: 345 core library, 33 scourged library and 24 Python manager
  harness checks pass.
- `test_package_qml.sh`: 19 Qt 6 offscreen checks, including the 1280x630 and
  1920x630 page render, Start/Stop request bodies with `approve:true`, Stop
  waiting for Off then `goHome`, the cold-page cached-mirror regression, and the
  real `AdapterTileDelegate`/`AdapterPageHost` contract: generation markers,
  adapter-owned tile geometry, `pageHost`/`closeRequested`, and the
  config-owned status port/data path.
- Phase 1B planner (manager 0.9.0): `scourge-pkg plan` succeeds for both
  bundles, deterministically. The pinned evidence is the fixture-payload plan
  in `docs/plan-evidence.json` (fixed stand-in binaries;
  `tests/test_plan_evidence.py` recomputes it): normal `plan_id`
  `plan-5315c564249ef1fe`, `plan_sha256`
  `5315c564249ef1feeef70605a6171225ab847ec34fbec23bc24c309c9d4f25d9`
  writes 13 files; owner `plan_id` `plan-6ec60a90a67ff84d`, `plan_sha256`
  `6ec60a90a67ff84dde14ee2dbb0ca51b46234e4c7e70e10cc9b0d30f0d11b0b5`
  writes 12 files. Both emit `unsigned-bundle` hard/H1 (the smoke bundle is
  unsigned), `missing-car-evidence` soft and `validation-not-car` soft
  warnings; the owner plan also emits `package-ui` hard and
  `airplay-owner-override` hard/H1, the platform's security-reduction
  classification: accepting that plan needs `--confirm-h1` in addition to the
  per-warning IDs. Payload bytes are plan inputs, so a plan over the locally
  built receiver/helper/audio has different hashes and is not pinned. This is
  plan evidence only; apply/remove/rollback is exercised separately in temp FS
  (see the lifecycle section); a 2026-12-16 owner-observed bench session
  exercised the normal package install/start/stop/remove on the car, while
  structured car apply/rollback validation and follow-up re-tests remain
  pending.
  `/service` Start/Stop, removal safety, wants sweep and the state record have
  separate offline manager tests.
- `test_plan_evidence.py` (opt-in, not part of `test_scpkg.py`): rebuilds both
  bundles from fixed fixture binaries, plans them with a throwaway
  `SCOURGE_ROOT`/`SCOURGE_FS_ROOT`, and fails when
  `docs/plan-evidence.json` or the hashes quoted here drift. Run it after any
  manager, manifest or payload change:
  `python3 packages/airplay/tests/test_plan_evidence.py --build-manager`.
- `test_scpkg.py` first-start/fixture checks include the owner config seed and
  owner `status.json` path; the Rust config tests cover first-start defaults.
- Adapter host: `packages/ui-adapter-spike/tests/test_adapter.sh` runs 15 Qt 6
  offscreen cases over a fixture registry; the production adapter gate
  `packages/scourge-ui/tests/adapter/test_adapter_qml.sh` runs 17 cases
  (including optional metadata override/clearing preservation). Both cover
  subtitle/glyph preservation, manifest-owned `qml_generation`, page host/close
  and adapter-owned tile geometry. The main
  `tools/vm/tests/test_adapter_real_registry.py` test (1 Python test plus 5 QML
  cases) covers the main Tweaks/Battery/Reboot packages, not AirPlay; the
  AirPlay owner-override tile markers are checked by `test_scpkg.py` and the
  packaged page/tile contract is checked by `test_package_qml.sh`. Neither is
  vendor Qt 5 or the car.
- Networking host: 15 Qt 6 offscreen QML cases (13 test functions plus
  init/cleanup) over the curated fixed-catalog host. The tests load fixture
  provider pages (including the `airplay` fixture as `../airplay/Page.qml`)
  and assert the AirPlay tab is rightmost after SSH plus `embedded`/geometry
  on the WiFi component fixture; the packaged AirPlay page and its `embedded`
  marker are covered by `test_package_qml.sh`/`test_scpkg.py`, not vendor Qt 5
  or the car.
- Lifecycle: 3 temp-FS tests (apply/remove, default Off, owner H1, rollback);
  see the lifecycle section. No structured car apply/rollback validation
  claim: the 2026-12-16 owner-observed bench session exercised the normal
  package install/start/stop/remove, but rollback and follow-up re-tests
  remain pending.
- Audio parser (P5a): 15 host tests over the strict u32-LE dump walk and
  synthetic fixtures; decode/ALSA (P5b) hooks report `blocked`, never `pass`
  from the host.
- Full `tools/vm` suite: 774 tests with the reviewed 4 failures + 2 errors
  (environment-dependent, 88 skipped); not a clean pass and not a car run.

## Blockers

- Package-platform Phase 3: the curated Networking host maps the `airplay`
  package to `../airplay/Page.qml` with `embedded` geometry (offline Qt 6
  fixture tests; the packaged page has its own Qt 6 suite), and the shared
  adapter host runs offline (Qt 6) over fixture registries and the packaged
  owner tile page. Still pending: vendor Qt 5.4 evidence on the real HomeScreen
  base and the car runtime. Dynamic package QML stays blocked until that vendor
  evidence exists.
- Owner-override acceptance, not classification: the platform emits the
  `airplay-owner-override` hard/H1 warning for this capability, so apply needs
  every hard-warning ID plus `--confirm-h1`. The classification gap is closed.
  The remaining owner-override gaps are car evidence (including owner-override
  car classification) and vendor Qt 5.4 evidence. The package does not
  self-certify the warning, and the owner bundle stays WIP.
- Real vendor evidence: the 2026-12-16 car session observed the normal
  package start/stop (manager route), rightmost tab, portrait video, exact
  firewall rules, and no residual process/listener after stop/removal. Still
  pending on the car: the follow-up foreground/return-Home/rotation/audio
  fixes, optional PIN legacy sender, CarPlay coexistence while Off/On, audible
  audio through `media_mixer`, aspect-correct fixed 1920x720 rotation, and for
  the owner/legacy Rust lane AAC-ELD to PCM and the exact ALSA route.
- The manager `/service` endpoint is 8094. The receiver example config
  declares `http_bind: 127.0.0.1:8096`; the package page reads that config and
  does not embed the port.
- Schema-2 manager tests cover plan, exact receipt authority, `/service`
  Start/Stop (`approve:true`, bounded deadline; AirPlay Start exempt from the
  Park check), removal safety, wants sweep and service state. The temp-FS lifecycle covers
  apply/remove/default Off/H1/rollback. Still pending: structured car
  apply/rollback validation (the 2026-12-16 owner-observed bench session
  covered normal package install/start/stop/remove, not rollback or the
  follow-up fixes), default-Off-after-reboot on the car, real systemd
  behavior, and legacy-conflict cleanup. The static bundle tests cover
  manifest/service/path/prior and the Qt 6 page/adapter smoke only.
- Do not install either bundle on a car as a finished package until vendor
  Qt 5.4 evidence, car apply/rollback and the car gates pass.
