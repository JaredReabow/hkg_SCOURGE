# AirPlay package (schema-2 draft)

Status: **WIP / offline-validated.** The Phase 1B schema-2 planner/apply and
Park gate are on main (manager 0.7.0); both bundles produce a successful
`plan` (with the package-UI and unsigned-smoke hard warnings). `POST /service`
runtime control and the adapter host are still missing, so the page cannot
start/stop the unit yet. Nothing here is car-validated.

## Variants

| Bundle | id | Policy | Safety |
|---|---|---|---|
| `airplay-0.1.0.scpkg` | `airplay` | `park_only` | Default, fail closed |
| `airplay-owner-override-0.1.0.scpkg` | `airplay-owner-override` | `always` | **UNSAFE** owner override |

Both variants have class `app`, scope `package` and manager minimum `0.7.0`.
The normal package has lineage `scourge.airplay`; the unsafe variant has
lineage `scourge.airplay.owner-override`, its own id, adapter paths, unit and
`/rw_data/airplay-owner-override` data. Their `relations.conflicts` entries
name each other hard, so only one can be installed at a time. Switching is an
explicit replacement and therefore a manager Hard warning, not a coexistence
case.

The normal package is the default recommendation. The
`airplay-owner-override` package is a security reduction and must be classified
by the platform as a hard/H1 warning with explicit owner consent; the package
does not self-certify that warning.

## Default Off and the projection surface

- The package installs `airplay-receiver.service` **disabled and inactive**.
- There is no `[Install]` section, no `Wants=carplay_mdnsd.service` and no
  `Restart=always`.
- The manifest declares `enable:false`, omits `start` (install without
  starting) and currently sets `runtime_control:false`. The page is wired to
  the manager's `POST /service`, but that API is not in the Phase 1B planner
  checkpoint; until it exists the page reports "control unavailable" and does
  not claim Start/Stop works. It never calls `systemctl`.
- Start is labelled **On, may interrupt CarPlay**; Stop tears down the receiver,
  mDNS advertisement, helpers, pipelines and the ivi surface, then returns Home.
- Every reboot returns to Off because runtime Start does not enable the unit.
- The normal package cannot select `always`: `allow_policy_override` is false
  and `/set?policy=always` is refused. The owner-override bundle installs the
  `UNSAFE-OWNER-OVERRIDE.txt` marker. On first start the owner variant seeds
  `/rw_data/airplay-owner-override/config.json` with `always`, its own helper
  paths and its own data directory; an existing owner config is preserved and
  the marker still owns the gate.

## Install layout

```text
/app/share/scourge/packages/airplay/bin/airplay-receiver
/app/share/scourge/packages/airplay/bin/airplay-helper
/app/share/scourge/packages/airplay/bin/airplay-audio       (when built)
/app/share/scourge/packages/airplay/airplay.json.example
/app/share/scourge/packages/airplay/licenses/THIRD_PARTY_NOTICES.md
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/assets/...
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml
/etc/systemd/system/airplay-receiver.service
/rw_data/airplay/                                      owner data, preserved

The owner-override package uses its own parallel tree:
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

The tile follows the adapter contract: `signal activated()`, `signal clicked()`,
no fixed width/height or absolute position, and `qmlGeneration` equal to the
effective manifest generation (1; the current schema-2 `UiTile` model has no
explicit `qml_generation` member, so `test_scpkg.py` binds the marker to the
schema default and will follow the field when it lands).

The page is passive under the platform host: it exposes `qmlGeneration`,
`entry`, `pageHost` and `closeRequested`; the host owns `requested`, focus,
visibility, the `y: 90`/`height: 630` viewport and the input shield. It keeps
standalone `open()`/`close()`/`requested` for the legacy bootstrap. The status
port and data path come from the installed `airplay.json.example` (`http_bind`
and `data_dir`); the QML embeds neither 8096 nor a variant data path.

The package does **not** declare a UI contribution yet. The shared
`ui.contributions@1` contract landed as `docs/26-ui-contributions.md` (TS0:
schema and validator only); the adapter host/registry wiring is TS1+, so the
provisional host summary remains `docs/25-package-platform.md` §6. Do not add
a `ui.tabs` field or fork the contribution schema in this package.

The Networking fixed-map prototype lives at
`packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml`.
It queries `GET /packages`, intersects the installed ids with a reviewed
catalog, and loads only `../<catalog-page>/Page.qml`; a manager response can
never supply a QML path. See
`packages/scourge-ui/docs/NETWORKING-APP.md`.

## Media scope

- Video: always fitted/letterboxed into a fixed 1920x720 surface. There is no
  native or stretch mode.
- Mirror audio: AAC-ELD through the vendor appsrc helper.
- **ALAC/audio-only AirPlay is deliberately not supported.** The RAOP `cn`
  record is `3` (AAC-ELD) via the pinned vendored patch; Apple Music/audio-only
  AirPlay is out of scope.
- HLS, H.265, metadata/artwork, AirPlay 2 multi-room and DRM remain out of
  scope or disabled.

## Build and sign

```sh
# host check only
python3 packages/airplay/tests/test_scpkg.py

# local smoke bundle, no signature
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned

# owner-signed bundle; the key is never committed
SCOURGE_SIGNING_KEY=/path/to/owner-ed25519.pem \
    python3 packages/airplay/scripts/build_scpkg.py
```

Outputs are under `packages/airplay/out/scpkg/` (gitignored). The archive
contains `manifest.json`, `payload/` and, when signed, `manifest.sig` over the
exact manifest bytes. `--allow-unsigned` is for local smoke only.

## Legacy installer cleanup

The package does not migrate or overwrite a legacy USB install automatically.
Its unit destination is `/etc/systemd/system/airplay-receiver.service` and every
fresh-install payload entry is `prior: absent`, so an existing legacy unit is a
clean plan-time conflict. Run the legacy restore first, then apply the package.
The `/rw_data/airplay` owner data is preserved; legacy binaries under
`/rw_data/airplay/bin` must not be left as the executable path. A future
manager adoption path needs an exact inventory and is not in this draft.

## Evidence

- `test_scpkg.py`: 22 checks pass (manifest shape, per-file prior, payload/file
  hashes/modes, distinct variant paths, service/unit, no legacy payload,
  deterministic build, Ed25519 envelope).
- `test_package_qml.sh`: Qt 6 offscreen 1280x630 and 1920x630 page render,
  plus the real `AdapterTileDelegate`/`AdapterPageHost` contract: generation
  markers, adapter-owned tile geometry, `pageHost`/`closeRequested`, and the
  config-owned status port/data path.
- Phase 1B planner (manager 0.7.0, current main): `scourge-pkg plan` succeeds for
  both bundles, deterministically:
  normal `plan_sha256` `ef8cad9180fa10f3597a50463af1b689c2c1336f6f202e7fbd5001992390c1ad`
  writes 11 files; owner
  `8d3ffd5cb0f4e70198d2a20725ed653e4c8814dbf02718b8604e6ac4c53a60f8`
  writes 12. Both emit `package-ui` hard, `unsigned-bundle` hard/H1 (the
  smoke bundle is unsigned), `missing-car-evidence` soft and
  `validation-not-car` soft warnings. The owner plan has no
  security-reduction H1. This is plan evidence only; apply/rollback and
  `POST /service` are not exercised.
- `test_scpkg.py` first-start/fixture checks include the owner config seed and
  owner `status.json` path; the Rust config tests cover first-start defaults.

## Blockers

- Package-platform runtime control: `POST /service` and the UI control
  channel are still not implemented, so `runtime_control` stays `false` and
  the page reports "Package manager control unavailable". Default Off uses
  `enable:false` and omits `start`; do not set `start:false` or
  `runtime_control:true` before the service API lands.
- Owner-override safety classification: the Phase 1B planner emits no
  security-reduction H1 for this package; its only H1 is the unsigned-bundle
  warning. Do not install the owner bundle until the platform supplies that
  classification (or an explicit signed owner acknowledgment). The package
  does not self-certify it.
- Package-platform Phase 3: adapter host/registry consumption of
  `ui.contributions@1` (TS0 schema/validator landed).
- Real vendor evidence: AAC-ELD to PCM and then to the exact ALSA route;
  aspect-correct fixed 1920x720 surface and rotation; CarPlay coexistence.
- The manager control endpoint remains 8094. The receiver example config
  declares `http_bind: 127.0.0.1:8096`; the package page reads that config and
  does not embed the port.
- Manager tests still pending until schema 2/runtime control exists:
  plan/apply/remove/rollback, default Off after reboot, service start/stop
  through `POST /service`, and legacy-conflict cleanup. The static bundle tests
  cover manifest/service/path/prior and the 1280/1920 Qt page smoke only.
- Do not install either bundle on a car as a finished package until the
  manager and adapter gates pass.
