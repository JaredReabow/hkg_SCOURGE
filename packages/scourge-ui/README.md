# SCOURGE UI

The home-screen tile and full-screen five-rail overlay. The tile is placed by
the existing first-party allocator; `scripts/patch_advanced.py` adds three page
instances and the overlay, then `packages/common/qml_layout.py` normalizes
placement. The overlay provides Overview, Packages, Layout, Diagnostics and
Settings; Terminal is a tool under Diagnostics.

## Production adapter host (P1, offline-only)

`scripts/patch_adapter.py` adds the platform-owned package adapter after the
SCOURGE tile/page patch. The QML lives in
`artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-adapter/`:

| File | Role |
|---|---|
| `AdapterRegistry.qml` | reads `/rw_data/scourge/ui/registry.json`, contains QML paths, generation-keyed URLs |
| `AdapterLayout.qml` | reads `/rw_data/scourge/ui/layout.json` (pages, cells_per_page, tiles, all_apps) |
| `AdapterLane.qml` | joins the pair by `(package, tile_id)` and renders the manager's page/cell on one OEM page |
| `AdapterTile.qml` | one cell; verifies the package `qmlGeneration`, shows activation pending |
| `AdapterPageHost.qml` | y=90, height=630, z=2100 page lifecycle, shield, focus, close hooks, driving policy |

The patcher inserts one `AdapterLane` beside each OEM `QMenuPageNoDrag` page,
`AdapterPageHost` above `ScourgePage`, and rewrites `computeCustomLayout()` so
the legacy first-party tiles (including `ScourgeTile`) skip the cells the
adapter occupies. The adapter never invents a coordinate: `layout.json` is
authoritative for `page`/`cell`, a missing/corrupt pair renders no tiles and a
visible BLOCKED banner, and a layout/registry revision mismatch fails closed.
`layout.json` currently carries package-relative QML fields, so the join key is
`(package, tile_id)` and `registry.json` is the authoritative normalized
`tile_qml`/`page_qml` source; order and `allow_driving` must agree. Packages
cannot supply a QML path; only the registry's contained paths load.

Driving: a manifest `allow_driving` false/absent is a hard block while
`AppHomeModel.drivingRestriction` is true (warning pane); no page property can
bypass it. A manifest-allowed page whose loaded page item declares
`drivingPolicy: "allow"` opens directly with no dialog or acknowledgement
(Battery). A manifest-allowed page with missing/unknown/`"confirm"` policy
shows the owner acknowledgement once per moving session; it resets when a
different page is requested or the vehicle parks. The host re-checks the
policy at load/reveal and on a mid-drive restriction change, so a late load
cannot reveal a confirm page without acknowledgement. It closes on foreground
loss, system popup, Back, screen/page change, `requestHomeByPP`, and the
page-specific driving policy; a registry generation change reloads through the
generation-keyed URL, and a late load after `close()` cannot reopen the host.
Home/Star is not a host-global hook: the steering-wheel key is a session-bus
event QML never sees. It is a page/package-daemon concern — a page that
receives its own daemon `home_seq`/`star_seq` can close the host via
`closeRequested`. `AdapterRegistry`/`AdapterTile` treat title/subtitle/glyph as
optional non-empty overrides and restore tile-authored values when same-key
metadata is cleared; `AdapterPageHost` warning labels fall back
title → id → `This app`. The production adapter Qt gate is **17/17**
(2026-12-22), including metadata regression fixtures.

P1 limits, stated honestly: All Apps overflow is shown as a visible BLOCKED
banner, not rendered (the OEM All Apps host integration is P1.5). Legacy
Battery/Tweaks/WiFi installers still insert their own tiles; on a car that has
them, the adapter can duplicate those package tiles until the legacy installers
are migrated. Re-running `patch_advanced.py` after `patch_adapter.py` discards
the adapter helper; run them in that order (as `build_overlay.sh` does).

The production adapter is Qt 6 offscreen-tested only. Vendor Qt 5.4, the
external stock-init VM and the car are pending; nothing here is car-validated.

Run from `packages/scourge-ui/`:

```sh
python3 scripts/make_icons.py   # no CLI args; optional SCOURGE_ICON_OUT overrides output dir
SCOURGE_STOCK_QML=/path/to/QHMI_HomeScreenMain_Advanced.qml \
    sh scripts/build_overlay.sh out/qml_eco3.0
# The stock HomeScreen/main.qml is required as a sibling (or set
# SCOURGE_STOCK_MAIN_QML) so the root-shell OSK can exempt the dimBG shield.
sh tests/test_patcher.sh
sh tests/test_qt_runtime.sh
SCOURGE_VM=1 sh tests/test_vendor_qt.sh   # usable VM only; SKIPs elsewhere
sh tests/adapter/test_adapter_qml.sh
```

On open the page probes `http://127.0.0.1:8094/health`. A reachable manager
switches to live mode and removes the preview marker; only an unreachable
manager (or an explicit host `forcePreviewMode`) loads
`component/scourge/ScourgeDemoData.qml` and shows
`Manager unavailable · preview`.

Live mode uses the manager endpoints from docs/25: `/packages` and
`/status?id=...` for the list/detail, `/plan` and `/jobs` for consent and
progress, `/layout/tiles` for placement, `/ui/contributions?host=...` for the
host registries, `/adopt` for exact inventory verification, plus `/config`,
`/vehicle`, `/receipts/last`, `/health` and `/logs`. Plans use the snake_case
PlanView fields (`plan_id`, `plan_sha256`, `consent_fp`, and
`warnings[].accept_required`/`h1`/`code`); a coded hard warning is accepted by
its `code` in `accept_warnings`, an uncoded one by its ID, and apply always
sends the full `accepted_warning_ids` set plus `confirm_h1`. `allow_unsigned`
is only sent when the owner ticks the bundle dialog's allow-unsigned control,
which is OFF for every new dialog; the manager still raises its own unsigned
H1. The UI never sends a wildcard or accept-all consent.

Rendered states are generated by the Qt offscreen test to
`/tmp/opencode/scourge-app/` by default (override with `SCOURGE_QT_OUT`). The
suite covers the preview shell and a loopback manager stub (listing, status
detail, plan/apply, warning/H1 consent, job progress, adoption, layout,
contributions and manager-unavailable fallback) at 1920x630 and 1280x630. The
stub is test data only and does not implement package transactions. The icon
is original two-color artwork; the supplied stock preview image is not used.
The terminal opens only after acknowledgement and a 650 ms hold, closes on
leaving Diagnostics or foreground loss, and has a 5-minute idle close.

Known integration gap: legacy package installers replace the Advanced QML
with pre-generated variants and can remove the SCOURGE tile. Until those
packages migrate to the adapter, install them before the overlay or re-apply
it. The UI is offline/Qt-tested only; vendor Qt5, the schema-2 manager and car
validation remain pending.

`tests/test_vendor_qt.sh` is the vendor-Qt probe. It runs this overlay on the
vendor Qt 5.4 `qmlscene` inside the usable VM (docs/22), grabs a 1920x630 frame
and records the runtime version, frame size and screenshot sha256; a runtime
that is not 5.4 is refused, so a Qt 6 host prints
`SKIP: vendor Qt 5.4 not available (found Qt 6.x)` and can never report PASS.
The version is read from the selected binary (`--verbose`, `-v`/`--version`, or
its linked QtQuick library), never from qmake, so a stray qmake claiming 5.4
cannot authorize a pass; `tests/test_vendor_qt_guard.sh` is the negative
control for that. Vendor singletons are stubbed exactly as in
`tests/test_qt_runtime.sh`, so a
PASS would mean vendor-engine construct compatibility, not AppHomeScreen host
fidelity. **No vendor-Qt result exists yet**: the probe SKIPs on a Qt 6-only
host (`found Qt 6.12.1` here) and needs the usable VM, so vendor Qt 5.4
compatibility stays unmeasured rather than validated.

## Networking prototype (WIP)

The schema-2 `networking` package (current manifest 0.1.7) ships this
fixed-catalog **Networking** tab host; `networking-ssh` 0.1.0 overrides the SSH
tab and `netbridge` 0.1.4 adds the Pi Netbridge tab. Car evidence is
0.1.5/0.1.6-era (the rightmost AirPlay tab and Pi Netbridge tab were observed
on the owner car 2026-12-16); the 0.1.7 AirPlay-order merge is offline/VM
validated only pending a car re-test, and nothing here is vendor-Qt/car
validated as a finished release. See `docs/38-installation-and-migration.md`
for installation/migration.

- `HomeScreen/scourge-packages/networking/Page.qml` — curated tab host.
- `component/scourge-packages/networking/Tile.qml` — adapter tile.
- `docs/NETWORKING-APP.md` — contract, allowlist and `docs/26-ui-contributions.md` (TS0 landed; dynamic registry host wiring still WIP) with the fixed-map fallback.
- `tests/networking/` — Qt 6 offscreen test and manager stub.

The host queries `GET http://127.0.0.1:8094/packages`, intersects the returned
ids with a static catalog (WiFi sections, SSH override, AirPlay, Pi Netbridge),
and loads only the reviewed `../<catalog-page>/Page.qml` path. A manager
response can never supply a QML source, URL or path.

```sh
sh tests/networking/test_networking_qml.sh
```

The test is offline Qt 6 only (15 QML cases); vendor Qt 5 and a fresh car
run of the current host remain pending.

## AltUI (experimental / WIP)

**Status: Experimental / WIP.** This is an alpha platform-managed alternate
Home grid prototype, not a finished or default Home UI. Stock Home stays the
default and fallback; the car deployment is a prototype for evaluation only.
VM-tested 2026-12-21 on the authentic stock-init VM at 1920x720 (vendor Qt 5.4
AppHomeScreen); 1280x720 narrow and car validation of the hide/order/reorder
additions remain pending. The configuration/evaluation guide is
[`docs/39-altui.md`](../../docs/39-altui.md).

`scripts/patch_altui.py` injects the experimental **AltUI** launcher tile and a
platform-managed Home grid overlay into either the stock AppHomeScreen host
(authentic VM) or the SCOURGE advanced/adapter-patched host (car). The QML
lives in `component/scourge-altui/`:

- `AltUITile.qml` — temporary launcher tile (stock VM host: Home page 2 last cell; adapter host: next allocated free slot, so it cannot overlap a package/OEM tile).
- `AltUIPage.qml` — overlay at y=90, h=630, z=2200; two app-grid pages, no
  widget page; stock status bar/background stay visible. Reads
  `/rw_data/scourge/ui/altui.json` through `AltUIConfig.qml`, provides the
  bottom **Reorder Icons** button/edit bar, and owns the AltUI-local reorder
  session. On the adapter host it also instantiates
  `AdapterRegistry`/`AdapterLayout`/`AdapterLane` for the
  manager-published package tiles and the legacy `ScourgeTile` at the host's
  `firstEmptySlot(0)` (delegating activation to the host page hosts); package
  and Home cells are reserved so a reorder never places an OEM icon under
  them. The stock VM host leaves adapter lanes disabled
  (`adapterHostEnabled` false).
- `AltUIGrid.qml` — enumerates `AllMenuPage1Display`/`2Display` and reloads on
  the host model-update signals. With no custom `order`, it preserves one grid
  cell per OEM model row (invisible/dummy rows stay blank; hidden rows leave a
  blank cell in place). A custom per-page `order` compacts visible OEM icons,
  supports moving an icon to the other page, and falls the affected page open
  to the base stock-cell layout inside AltUI (with a visible notice/log) if it
  would overflow. It uses
  the stock `QMenuItemNoDrag` delegate and `EVT_MAIN_LIST_ITEMCLICKED` event.
- `AltUIConfig.qml` + `AltUILayout.js` — schema-1 host JSON reader, token
  catalog from verified OEM itemIDs, hot reload while AltUI is visible, and
  loopback writer client. Missing, empty, malformed or invalid JSON fails open
  inside AltUI to defaults (all apps visible, stock OEM row order; AltUI stays
  open and does not switch to stock Home) and logs the reason; no partial
  document is applied. Array lengths are bounded. In-flight GETs are
  invalidated on save so a stale poll cannot overwrite saved text.
  `AltUITranslations.js`
  carries all new user-facing hints/status strings for the 26 shipped
  AppHomeScreen locales; stock labels continue through `TranslationsModel`.
- `AltUIButton.qml` — 54 px touch button using theme roles, slide-off press
  cancellation and stock translation keys (`STR_HOME_REARRANGE_ICONS`,
  `STR_HOME_CANCEL`, `STR_HOME_OK`,
  `STR_HOME_POP_TRY_AGAIN_PARKING_VEHICLE`).
- `AltUIHomeTile.qml` — return tile (page 2, last cell) that closes AltUI to
  stock Home. The page-2 last cell is reserved from OEM/app order; if a package
  layout claims it, AltUI shows a collision warning instead of silently
  overlapping.

### Host JSON (`/rw_data/scourge/ui/altui.json`, experimental)

The file is a plain user preference, not manager-derived registry/layout
state. Edit it from the host; AltUI polls it once per second while visible and
applies changes without closing the page. A schema-1 example hiding the six
requested apps:

```json
{
  "schema": 1,
  "hidden": [
    "phone", "bluelink", "hyundai-live",
    "voice-memo", "notifications", "manual"
  ]
}
```

Tokens map to the stable OEM itemIDs captured on the stock-init VM: `phone`
18, `bluelink` 20, `hyundai-live` 29, `voice-memo` 22, `notifications` 37,
`manual` 36 (also `ev` 5, `map` 1, `navigation` 2, `phone-projection` 19,
`valet-mode` 39, `radio` 4, `media` 401, `quiet-mode` 33, `settings` 24).
Numbers/`"id:18"` are accepted; unknown tokens are ignored; labels/locales are
never matched. Hidden apps leave blank cells in place unless a custom `order`
is present (then visible OEM icons compact). Package/legacy/Home tiles remain
managed/fixed and are not hidden or reordered by this file.

Optional per-page order (left-to-right, top-to-bottom; two arrays, page 1 and
page 2):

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

Unknown IDs/unlisted live apps merge deterministically (known IDs in listed
order, then remaining default-page visible apps in stock order); an ID listed
on the other page moves there. For richer layout changes use the on-screen
editor.

### Reorder Icons UI/UX (experimental)

- Bottom-right **Reorder Icons** (`STR_HOME_REARRANGE_ICONS`, localized by the
  stock translations; long-press 650 ms on an OEM tile is a shortcut) enters
  AltUI-local edit mode. All new hints/errors use the 26-locale
  `AltUITranslations.js` table. Driving restriction blocks entry with an
  AltUI-local stock-styled parking popup (stock parking string + OK) and
  cancels an in-progress edit, showing the same popup if it flips mid-edit.
- Tap an icon, then tap its new position (another icon or a `+` cell). Tap the
  page-dot buttons to switch pages while an icon is selected; tap the selected
  icon again to deselect. Cancel (`STR_HOME_CANCEL`) discards; OK
  (`STR_HOME_OK`) saves. Back dismisses the parking popup first, then cancels
  edit mode; a further Back closes AltUI. Home/Star and other host close hooks
  still close AltUI and clear edit state. Package/legacy/Home tiles stay fixed
  and are dimmed during edit with a localized fixed-tile note; they are
  read-only.
- Apply POSTs the schema-1 document to the experimental loopback writer
  `http://127.0.0.1:8105/ui/altui`. The writer source is
  `host/altui-configd.c`; build/run it with:

  ```sh
  sh scripts/build_altui_configd.sh out/altui-configd
  ./out/altui-configd --port 8105   # root defaults to /rw_data/scourge
  ```

  It binds loopback only, serves `GET /health` and accepts writes on `POST
  /ui/altui` with a JSON content type (415 otherwise); when `Host`/`Origin`
  headers are present it checks that their values start with loopback forms,
  otherwise it does not reject the request. It validates schema-1 JSON and
  bounded tokens, rejects malformed/oversize bodies and atomically writes
  `ui/altui.json` under its
  fixed root (test-only `--root`/`--port` flags override the CLI defaults,
  never the HTTP path). The QML client expects HTTP 200 and treats any other
  status or network error as `Not saved`, keeping the last applied layout. It
  is not a hardened HTTP service or installed as a service, and is not
  deployed to the car.
- If the writer is unavailable/rejects the save, the grid reverts to the last
  applied layout (the host file is untouched) and AltUI shows a localized
  `Not saved: …` message; it never renders a fake saved state. An external
  JSON edit while editing cancels the draft and shows the updated layout.
  Overflow falls back the affected page to the base stock-cell layout inside
  AltUI and keeps a visible notice while the overflowing configuration remains
  active (including across hidden reloads).

Home/Star steering-wheel handling: QML cannot see the hardware key; AltUI
closes on `AppHomeModel.buttonSKHomeClicked`/`buttonBackClicked`, foreground
and screen changes, and polls the existing car daemons' `home_seq` counter
(`http://127.0.0.1:8088/status`, fallback `:8091/status`) with independent
seeded baselines. In the VM the same polling is exercised with a local
`home_seq` stub. `build_overlay.sh` runs `patch_altui.py` after
`patch_adapter.py`; `tests/test_patcher.sh` covers both stock and adapter hosts.
Offline gates for the new work:

```sh
sh tests/altui/test_configd.sh
sh tests/altui/test_altui_qml.sh
sh tests/altui/test_altui_grid_qml.sh
```

`test_altui_qml.sh` covers the config parser/writer, localization table and
pure order/move/catalog rules (2026-12-22: 15/15); `test_altui_grid_qml.sh`
stubs the stock delegate/theme to cover grid filtering, hidden/dummy
exclusion, cross-page catalog entries, reserved cells, distinct edit slot
indexes, overflow fallback and edit draft cells (6/6); `test_configd.sh`
covers the writer's schema/token/bounds, request-header handling,
malformed/oversize refusal and atomic-write rules. Full
AltUI page chrome, parking popup, package/Home layers and lifecycle are
covered by the stock-init VM run (2026-12-21, 1920x720; 1280x720 and car still
pending), not by these Qt 6 stub gates.
