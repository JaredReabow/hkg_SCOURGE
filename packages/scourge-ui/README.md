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
`closeRequested`.

P1 limits, stated honestly: All Apps overflow is shown as a visible BLOCKED
banner, not rendered (the OEM All Apps host integration is P1.5). Legacy
Battery/Tweaks/WiFi installers still insert their own tiles; on a car that has
them, the adapter can duplicate those package tiles until the legacy installers
are migrated. Re-running `patch_advanced.py` after `patch_adapter.py` discards
the adapter helper; run them in that order (as `build_overlay.sh` does).

The production adapter is Qt 6 offscreen-tested only. Vendor Qt 5.4, the
external stock-init VM and the car are pending; nothing here is car-validated.

```sh
sh scripts/make_icons.py
SCOURGE_STOCK_QML=/path/to/QHMI_HomeScreenMain_Advanced.qml \
    sh scripts/build_overlay.sh out/qml_eco3.0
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

This branch carries a prototype **Networking** tab host for the package
platform. It is not installed by the legacy HomeScreen patcher and it is not
car-validated.

- `HomeScreen/scourge-packages/networking/Page.qml` — curated tab host.
- `component/scourge-packages/networking/Tile.qml` — adapter tile.
- `docs/NETWORKING-APP.md` — contract, allowlist and `docs/26-ui-contributions.md` (TS0 landed; host wiring TS1+) with the fixed-map fallback.
- `tests/networking/` — Qt 6 offscreen test and manager stub.

The host queries `GET http://127.0.0.1:8094/packages`, intersects the returned
ids with a static catalog (AirPlay, WiFi Client, CarPlay, SSH), and loads only
the reviewed `../<catalog-page>/Page.qml` path. A manager response can never
supply a QML source, URL or path.

```sh
sh tests/networking/test_networking_qml.sh
```

The test is offline Qt 6 only; vendor Qt 5, the adapter host, the schema-2
manager and the car remain pending.

## AltUI (experimental / WIP)

**Status: Experimental / WIP.** This is an alpha platform-managed alternate
Home grid prototype, not a finished or default Home UI. Stock Home stays the
default and fallback; the car deployment is a prototype for evaluation only.

`scripts/patch_altui.py` injects the experimental **AltUI** launcher tile and a
platform-managed Home grid overlay into either the stock AppHomeScreen host
(authentic VM) or the SCOURGE advanced/adapter-patched host (car). The QML
lives in `component/scourge-altui/`:

- `AltUITile.qml` — temporary launcher tile (stock VM host: Home page 2 last cell; adapter host: next allocated free slot, so it cannot overlap a package/OEM tile).
- `AltUIPage.qml` — overlay at y=90, h=630, z=2200; two app-grid pages, no
  widget page; stock status bar/background stay visible. On the adapter host it
  also instantiates `AdapterRegistry`/`AdapterLayout`/`AdapterLane` for the
  manager-published package tiles and the legacy `ScourgeTile` at the host's
  `firstEmptySlot(0)` (delegating activation to the host page hosts); the stock
  VM host leaves those disabled (`adapterHostEnabled` false).
- `AltUIGrid.qml` — enumerates `AllMenuPage1Display`/`2Display` and reloads on
  the host model-update signals, preserves one grid cell per OEM model row
  (invisible/dummy rows stay blank), supports `hiddenOemIds` and
  `managedTiles` (defaults empty for visual equivalence), and uses the stock
  `QMenuItemNoDrag` delegate and `EVT_MAIN_LIST_ITEMCLICKED` event.
- `AltUIHomeTile.qml` — return tile (page 2, last cell) that closes AltUI to
  stock Home.

Home/Star steering-wheel handling: QML cannot see the hardware key; AltUI
closes on `AppHomeModel.buttonSKHomeClicked`/`buttonBackClicked`, foreground
and screen changes, and polls the existing car daemons' `home_seq` counter
(`http://127.0.0.1:8088/status`, fallback `:8091/status`) with independent
seeded baselines. In the VM the same polling is exercised with a local
`home_seq` stub. `build_overlay.sh` runs `patch_altui.py` after
`patch_adapter.py`; `tests/test_patcher.sh` covers both stock and adapter hosts.
