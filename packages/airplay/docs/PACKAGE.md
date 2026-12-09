# AirPlay package (schema-2 draft)

Status: **WIP / offline-validated.** The schema-2 manager is 0.8.0; both
bundles produce a successful `plan` (package-UI hard, unsigned-smoke hard/H1;
the owner bundle adds the `airplay-owner-override` hard/H1 security-reduction
warning). Runtime control is implemented receipt-first: the page posts
`{"id","action","approve":true}` to the manager's loopback `/service`, Start
requires a matching `service_specs` grant plus a fresh Park/verify decision,
Stop requires the receipt/guard/systemd but not Park, and each action is
bounded to roughly 10 s. Removal refuses a running declared unit and sweeps
stale `*.wants` links. The adapter host/registry is still pending, so this is
offline-validated only; nothing here is car-validated.

## Variants

| Bundle | id | Policy | Safety |
|---|---|---|---|
| `airplay-0.1.0.scpkg` | `airplay` | `park_only` | Default, fail closed |
| `airplay-owner-override-0.1.0.scpkg` | `airplay-owner-override` | `always` | **UNSAFE** owner override |

Both variants have class `app`, scope `package` and manager minimum `0.8.0`.
The normal package has lineage `scourge.airplay`; the unsafe variant has
lineage `scourge.airplay.owner-override`, its own id, adapter paths, unit and
`/rw_data/airplay-owner-override` data. Their `relations.conflicts` entries
name each other hard, so only one can be installed at a time. Switching is an
explicit replacement and therefore a manager Hard warning, not a coexistence
case.

The normal package is the default recommendation. The
`airplay-owner-override` package is a security reduction: it declares
`provides: airplay.owner-override@1` and a hard conflict with
`airplay.park-only@1`, and the platform maps that capability to the
`airplay-owner-override` hard/H1 warning with explicit owner consent. The
package does not self-certify or downgrade that warning.

## Default Off and the projection surface

- The package installs `airplay-receiver.service` **disabled and inactive**.
- There is no `[Install]` section, no `Wants=carplay_mdnsd.service` and no
  `Restart=always`.
- The manifest declares `enable:false`, omits `start` (install without
  starting) and sets `runtime_control:true`. The page posts
  `{"id","action","approve":true}` to the manager's loopback `/service`; it
  never calls `systemctl`. The route is receipt-authoritative: only the exact
  owned unit is selectable, Start requires the stored grant and a fresh
  Park/verify decision, and Stop is not Park-gated but still requires the
  receipt, mutation guard and systemd. The manager bounds each action and
  returns 503 `service_start_timeout`/`service_stop_timeout` with "not
  confirmed"; the page currently renders any non-200 (including that 503) as
  "Package manager control unavailable", and its own 20 s bound reports
  "Start/Stop timed out".
- The page keeps unknown/missing receiver state as **Unknown**, never On, and
  reports a missing or refusing `/service` as "Package manager control
  unavailable".
- Start is labelled **On, may interrupt CarPlay**; Stop tears down the receiver,
  mDNS advertisement, helpers, pipelines and the ivi surface, then returns Home.
- Every reboot returns to Off because runtime Start does not enable the unit.
  Removal refuses a running declared unit, stops file-only units, and sweeps
  stale `*.wants` links inside the transaction.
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

Both manifests declare their listeners to the manager as `services[].listen`
requests: `tcp/127.0.0.1:8096` loopback for the status/policy API, and
`tcp/7100` on `wlan0` at LAN scope for the AirPlay media listener. The
declaration is a request only; enforcement is manager-owned (`docs/28`), and
the daemon still refuses a non-loopback `http_bind` and a `POST` without a
loopback `Host`.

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

# plan-evidence drift (builds scourge-pkg; needs scripts/00_fetch_rust.sh)
python3 packages/airplay/tests/test_plan_evidence.py --build-manager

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

- `test_scpkg.py`: 23 checks pass (manifest shape, per-file prior, payload/file
  hashes/modes, distinct variant paths, service/unit, no legacy payload,
  deterministic build, Ed25519 envelope).
- Manager tests: 235 core library, 26 scourged library and 24 Python manager
  harness checks pass; the full `tools/vm` suite is 733 tests with the reviewed
  four-failure/two-error environment-dependent baseline.
- `test_package_qml.sh`: 15 Qt 6 offscreen checks, including the 1280x630 and
  1920x630 page render, Start/Stop request bodies with `approve:true`, Stop
  waiting for Off then `goHome`, and the real
  `AdapterTileDelegate`/`AdapterPageHost` contract: generation markers,
  adapter-owned tile geometry, `pageHost`/`closeRequested`, and the
  config-owned status port/data path.
- Phase 1B planner (manager 0.8.0): `scourge-pkg plan` succeeds for both
  bundles, deterministically. The pinned evidence is the fixture-payload plan
  in `docs/plan-evidence.json` (fixed stand-in binaries;
  `tests/test_plan_evidence.py` recomputes it): normal `plan_id`
  `plan-46b56b4c96443d54`, `plan_sha256`
  `46b56b4c96443d547915aee751db9b488f535abc88a70afae5ee23793cec43c0`
  writes 11 files; owner `plan_id` `plan-f935b8b7be5c2e4b`, `plan_sha256`
  `f935b8b7be5c2e4bbe347bf81b7378595c32a073268a6f92140f0e4a6f0e8141`
  writes 12 files. Both emit `package-ui` hard, `unsigned-bundle` hard/H1 (the
  smoke bundle is unsigned), `missing-car-evidence` soft and
  `validation-not-car` soft warnings. The owner plan also emits
  `airplay-owner-override` hard/H1, the platform's security-reduction
  classification: accepting that plan needs `--confirm-h1` in addition to the
  per-warning IDs. Payload bytes are plan inputs, so a plan over the locally
  built receiver/helper/audio has different hashes and is not pinned. This is
  plan evidence only; apply/rollback and car execution are not exercised.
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

## Blockers

- Package-platform Phase 3: adapter host/registry consumption of
  `ui.contributions@1` (TS0 schema/validator landed) remains pending; the QML
  page is offline-tested only.
- Owner-override acceptance, not classification: the platform emits the
  `airplay-owner-override` hard/H1 warning for this capability, so apply needs
  every hard-warning ID plus `--confirm-h1`. The classification gap is closed.
  The remaining owner-override gaps are car evidence, adapter host/registry
  and owner-override car classification. The package does not self-certify the
  warning, and the owner bundle stays WIP.
- Real vendor evidence: AAC-ELD to PCM and then to the exact ALSA route;
  aspect-correct fixed 1920x720 surface and rotation; CarPlay coexistence.
- The manager `/service` endpoint is 8094. The receiver example config
  declares `http_bind: 127.0.0.1:8096`; the package page reads that config and
  does not embed the port.
- Schema-2 manager tests cover plan, exact receipt authority, `/service`
  Start/Stop (`approve:true`, Start Park/verify, bounded deadline), removal
  safety, wants sweep and service state. Still pending: schema-2
  apply/rollback of these bundles, default-Off-after-reboot on the car, and
  legacy-conflict cleanup. The static bundle tests cover
  manifest/service/path/prior and the Qt 6 page/adapter smoke only.
- Do not install either bundle on a car as a finished package until the
  adapter, apply/rollback and car gates pass.
