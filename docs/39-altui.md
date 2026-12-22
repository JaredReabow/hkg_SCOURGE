# 39 — AltUI: experimental alternate Home grid (WIP)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware `NE_E.EUR.S5W_L.001.001.260128`
(EU), theme `qml_eco3.0`.

**Status: experimental / WIP — not the default Home UI and not car-validated.**
Stock Home remains the default surface; closing AltUI returns to it. The prototype was rendered on
the authentic stock-init VM on 2026-12-21 at 1920×720 (vendor Qt 5.4
`AppHomeScreen`); 1280×720 and car validation of the hide/order/reorder
additions remain pending. The car deployment is a prototype for evaluation
only. A VM PASS is not car validation, and nothing in this document is a
finished-release claim.

This is the configuration/evaluation guide for AltUI. The package source
detail lives in `packages/scourge-ui/README.md`; installation and migration of
packages belongs to `docs/38-installation-and-migration.md` (AltUI itself is
not a package or an install route). See `docs/24-reference-vm.md`,
`docs/37-vm-iteration.md` and `docs/ui/` for the UI/VM lanes.

## 1. What AltUI is

`packages/scourge-ui/scripts/patch_altui.py` injects an experimental **AltUI** launcher tile and a
platform-managed alternate Home grid overlay into either:

- the stock `AppHomeScreen` host (authentic VM), or
- the SCOURGE advanced/adapter-patched host (car).

The overlay provides two app-grid pages (no widget page) while the stock
status bar and background stay visible. Stock Home remains underneath and is
the surface shown whenever AltUI closes. A missing, empty, malformed or
invalid host JSON does **not** close AltUI or switch to stock Home: `AltUIConfig.qml` fails open
inside AltUI to defaults (all apps visible, no custom order, stock OEM row
positions) and logs the reason, keeping the page usable. The
package/legacy/Home tiles are managed/fixed content: AltUI does not hide,
reorder or replace them.

The QML lives in
`packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-altui/`:

| File | Role |
|---|---|
| `AltUITile.qml` | alpha launcher tile; stock VM host uses Home page 2 last cell, adapter host allocates the next free slot so it cannot overlap a package/OEM tile |
| `AltUIPage.qml` | overlay at y=90, h=630, z=2200; two app-grid pages; reads `/rw_data/scourge/ui/altui.json` through `AltUIConfig.qml`; owns the bottom Reorder Icons button/edit bar and AltUI-local edit session; on the adapter host instantiates the manager registry/layout lanes and the legacy `ScourgeTile`, and reserves package/Home cells |
| `AltUIGrid.qml` | enumerates `AllMenuPage1Display`/`2Display` and reloads on host model-update signals; preserves OEM row positions without custom `order`, compacts/filters with a custom order, supports cross-page moves, falls back the affected page to the base stock-cell layout inside AltUI on overflow and gives every non-reserved cell a distinct slot index |
| `AltUIConfig.qml` + `AltUILayout.js` | schema-1 host JSON reader, token catalog from verified OEM itemIDs, 1 s hot reload while visible, loopback writer client; missing/empty/malformed/invalid JSON fails open inside AltUI to default hidden/order state (all apps visible, stock OEM row positions; not stock Home) and logs the reason; in-flight GETs are invalidated on save so a stale poll cannot overwrite saved text |
| `AltUITranslations.js` | all new user-facing hints/status strings for the 26 shipped AppHomeScreen locales; stock labels still use `TranslationsModel` |
| `AltUIButton.qml` | 54 px touch button using theme roles, slide-off press cancellation and stock translation keys |
| `AltUIHomeTile.qml` | return tile (page 2, last cell) closing AltUI to stock Home; that cell is reserved from OEM/app order and a package layout claiming it shows a collision warning instead of overlapping |

Home/Star steering-wheel handling: QML cannot see the hardware key. AltUI
closes on the host close hooks (`AppHomeModel.buttonSKHomeClicked`/
`buttonBackClicked`), foreground/screen changes, and polls the existing car
daemons' `home_seq` counter (`http://127.0.0.1:8088/status`, fallback
`http://127.0.0.1:8091/status`) with independent seeded baselines. In the VM
the same polling is exercised with a local `home_seq` stub.

## 2. Host JSON configuration (experimental)

The host file is a plain user preference at
`/rw_data/scourge/ui/altui.json` (read as `file:///rw_data/scourge/ui/altui.json`).
It is **not** manager-derived registry/layout state. The JSON is schema 1; the
reader polls it once per second while AltUI is visible and applies valid
changes without closing the page.

A minimal hide document:

```json
{
  "schema": 1,
  "hidden": [
    "phone", "bluelink", "hyundai-live",
    "voice-memo", "notifications", "manual"
  ]
}
```

Optional per-page order (two arrays, page 1 and page 2, left-to-right then
top-to-bottom):

```json
{
  "schema": 1,
  "hidden": ["voice-memo"],
  "order": [
    ["ev", "map", "navigation", "phone"],
    ["hyundai-live", "notifications", "manual"]
  ]
}
```

Tokens map to the stable OEM itemIDs captured on the stock-init VM:

| Token | OEM itemID | Token | OEM itemID |
|---|---:|---|---:|
| `map` | 1 | `navigation` | 2 |
| `radio` | 4 | `ev` | 5 |
| `phone` | 18 | `phone-projection` | 19 |
| `bluelink` | 20 | `voice-memo` | 22 |
| `settings` | 24 | `hyundai-live` | 29 |
| `quiet-mode` | 33 | `manual` | 36 |
| `notifications` | 37 | `valet-mode` | 39 |
| `media` | 401 | | |

Numbers and `"id:<n>"` are also accepted. Unknown tokens are ignored; labels
and locales are never matched. Hidden apps leave blank cells in place unless a
custom `order` is present, in which case visible OEM icons compact. Unknown
IDs/unlisted live apps merge deterministically: known IDs in listed order, then
remaining default-page visible apps in stock order; an ID listed on the other
page moves there. Array lengths are bounded and no partial document is applied.
Package, legacy and Home tiles are managed/fixed and are never hidden or
reordered by this file.

Editing the file externally while the reorder editor has a draft cancels the
draft and shows the updated layout. For richer layout changes use the on-screen
editor.

## 3. Reorder Icons editor (experimental)

- Bottom-right **Reorder Icons** (`STR_HOME_REARRANGE_ICONS`, localized by the
  stock translations; long-press 650 ms on an OEM tile is a shortcut) enters
  AltUI-local edit mode. All new hints/errors come from the 26-locale
  `AltUITranslations.js` table.
- Driving restriction blocks entry with an AltUI-local stock-styled parking
  popup (`STR_HOME_POP_TRY_AGAIN_PARKING_VEHICLE` + OK) and cancels an
  in-progress edit, showing the same popup if the restriction flips mid-edit.
- Tap an icon, then tap its new position (another icon or a `+` cell). Use the
  page-dot buttons to switch pages while an icon is selected; tap the selected
  icon again to deselect. Cancel (`STR_HOME_CANCEL`) discards; OK
  (`STR_HOME_OK`) saves. Back dismisses the parking popup first, then cancels
  edit mode; a further Back closes AltUI. Home/Star and other host close hooks
  close AltUI and clear edit state.
- Package/legacy/Home tiles stay fixed and are dimmed during edit with a
  localized fixed-tile note; they are read-only.
- Applying posts the schema-1 document to the loopback writer
  `http://127.0.0.1:8105/ui/altui`. If the writer is unavailable or rejects the
  save, the grid reverts to the last applied layout (the host file is
  untouched) and AltUI shows a localized `Not saved: …` message; it never
  renders a fake saved state.
- Overflow falls back the affected page to the base stock-cell layout inside
  AltUI with a visible notice while the overflowing configuration remains
  active (including across hidden reloads); AltUI itself stays open.

## 4. Loopback writer (`altui-configd`)

The writer source is `packages/scourge-ui/host/altui-configd.c`. It is a
host/VM evaluation helper, **not yet installed as a service and not deployed to
the car**. Build and run it manually:

```sh
# from the repo root
sh packages/scourge-ui/scripts/build_altui_configd.sh \
  packages/scourge-ui/out/altui-configd
./packages/scourge-ui/out/altui-configd --port 8105   # root defaults to /rw_data/scourge
```

`--root`/`--port` override the CLI defaults for tests/manual runs; they never
change the HTTP path. The writer binds loopback `127.0.0.1` only (it is not a
service and not deployed to the car) and:

- serves `GET /health`; writes use `POST /ui/altui` only (a non-POST
  `/ui/altui` returns 405; unknown paths return 404);
- requires a `Content-Type` beginning with `application/json` (415 otherwise);
- if `Host` or `Origin` headers are present, their values must start with the
  loopback form (`127.0.0.1`/`localhost`, or the `http://` origin forms),
  otherwise 403; a request without those headers is not rejected. This is a
  local helper guardrail, not authentication or a hardened HTTP service;
- validates the schema-1 document (required `schema: 1`, optional `hidden`
  token array and two-page `order` arrays; bounded token lengths/entries),
  rejects malformed/invalid JSON, trailing data and oversize bodies (16 KiB),
  and writes `<root>/ui/altui.json` atomically (0644) only on success.

The writer is a local evaluation helper with no authentication; keep it
loopback-only. The QML client (`AltUIConfig.qml`)
posts the schema-1 document with `Content-Type: application/json`, treats HTTP
200 as success and applies the written text locally; any other status or a
network error is shown as `Not saved` and leaves the displayed layout at the
last applied file. Those client expectations do not add enforcement: the
writer's own schema/header checks and the host file's fail-open behaviour are
the actual controls.

## 5. Evaluation, build and tests

The production overlay build runs
`packages/scourge-ui/scripts/patch_altui.py` after
`packages/scourge-ui/scripts/patch_adapter.py`
(`packages/scourge-ui/scripts/build_overlay.sh`). The patch anchors are
idempotent and refuse a missing/duplicated anchor rather than guessing.
`make_icons.py` takes no CLI arguments (optional `SCOURGE_ICON_OUT` selects
the output directory; it requires Pillow). From the repo root, follow the
existing build/test commands in `packages/scourge-ui/README.md`:

```sh
python3 packages/scourge-ui/scripts/make_icons.py
SCOURGE_STOCK_QML=/path/to/QHMI_HomeScreenMain_Advanced.qml \
  sh packages/scourge-ui/scripts/build_overlay.sh packages/scourge-ui/out/qml_eco3.0
sh packages/scourge-ui/tests/test_patcher.sh
sh packages/scourge-ui/tests/test_qt_runtime.sh
sh packages/scourge-ui/tests/adapter/test_adapter_qml.sh
sh packages/scourge-ui/tests/altui/test_configd.sh
sh packages/scourge-ui/tests/altui/test_altui_qml.sh
sh packages/scourge-ui/tests/altui/test_altui_grid_qml.sh
```

Observed offline gates on 2026-12-22:

- AltUI config/localization/layout Qt 6 suite: **15 passed**;
- AltUI grid stub Qt 6 suite: **6 passed**;
- `altui-configd` schema/request/atomic-write gate: **PASS**;
- production adapter Qt 6 gate: **17 passed** (includes adapter metadata
  preservation and AltUI-independent page/tile checks).

`test_altui_qml.sh` covers the config parser/writer, localization table and
pure order/move/catalog rules; `test_altui_grid_qml.sh` stubs the stock
delegate/theme to cover grid filtering, hidden/dummy exclusion, cross-page
catalog entries, reserved cells, overflow fallback and edit draft cells.
`test_configd.sh` covers the writer's schema/token/bounds checks, request
header handling, malformed/oversize refusal and atomic writes. Full AltUI page
chrome, parking popup, package/Home layers and lifecycle are covered by the
stock-init VM run (2026-12-21, 1920×720; 1280×720 and car still pending), not
by these Qt 6 stub gates.

## 6. Limits and rollback

- Not the default Home: stock Home remains the default surface and closing
  AltUI returns to it. Do not deploy AltUI as
  the only Home surface.
- Vendor Qt 5.4 evidence exists only for the recorded stock-init VM run at
  1920×720; 1280×720 narrow layout, rotation/theme edge cases and all car
  behavior remain unvalidated.
- The writer is not a service and not car-deployed; the host JSON is a
  preference file, not protected state. Keep an owner copy before evaluation.
- Evaluation on a real car requires explicit owner confirmation, the vehicle
  parked/off-road, and a recoverable host/VM setup (AGENTS rule 1/8; docs/12).
  Do not improvise a deployment or bypass the adapter/package gates; restore
  the stock host flow or remove the experiment overlay to return to stock Home.
- No package/Home tiles are reordered or hidden; no arbitrary package URL, QML
  path or remote code is loaded by AltUI. The fixed adapter/registry containment
  rules from `docs/25`/`docs/26` still apply.
- `docs/38-installation-and-migration.md` is the install/migration path for
  packages; this document only describes the experimental AltUI evaluation
  lane.
