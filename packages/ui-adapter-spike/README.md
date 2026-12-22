# HomeScreen adapter spike — tile/page contract

**Status: SPIKE / offline-validated only.** This is a platform-owned contract
probe, not the SCOURGE page and not a production manifest implementation. It
has passed the Qt 6 offscreen gate; it is **not car-validated** and the adapter
QML was not rendered inside the external stock-init VM. Nothing here is
committed as finished production code.

The spike answers one question before production manifests land: can a
platform-owned adapter load package tiles from a registry, place them without
touching the OEM grid, and own a package page's geometry, foreground close
hooks, and verified QML generation reload?

## Layout

```text
packages/ui-adapter-spike/
  qml/
    AdapterHome.qml          test-only Advanced-home composition
    AdapterContent.qml       Advanced lane: registry -> placed tiles
    AdapterAllMenus.qml      adapter-owned All Apps overflow lane
    AdapterTileDelegate.qml  one cell + generation check + pending badge
    AdapterPageHost.qml      open/close, foreground close hooks, shield, focus
    Registry.qml             manifest registry, revision poll, generation URLs
    demo/
      DemoTile.qml           example package tile (signal activated())
      DemoPage.qml           example package page content
  tests/
    fixtures/rw_data/scourge/ui/registry.json
    stubs/AppHomeModel.qml   offline foreground-state stub
    tst_adapter.qml          Qt Quick Test
    test_adapter.sh          offscreen gate + screenshot checks
    revision_server.py       test-only revision/generation writer
    check_contracts.py       static contract checks
    check_screenshots.py     pixel gate + sidecar
    real-registry/
      tst_real_registry.qml  gate against the manager-generated registry
      support/common/        first-party stubs for the stock component face
```

`qml/demo/` is package-shaped example content. The platform-owned files are
the four adapter QML files plus `Registry.qml`.

## Manifest and registry contract

The registry is a projection of installed manifests, not a second manifest
format. Each entry carries the manifest's authoritative `tile_qml` and
`page_qml`; the adapter never derives either path from an id.

The absolute manifest paths are the `docs/25` §3 paths:

```text
# one tile
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/Page.qml

# multiple tiles
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/tiles/<tile_id>/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/pages/<tile_id>/Page.qml
```

The offline fixture stores the same paths under a throwaway
`app/share/AppHomeScreen/qml_eco3.0/` tree; `Registry.qml` maps the absolute
manifest prefix through its `qmlRoot` property. No path is derived from an id.

Registry shape (the test fixture uses one single-tile and one multi-tile
entry):

```json
{
  "schema": 1,
  "revision": 3,
  "manifests": [
    {
      "id": "example",
      "tile_id": "clock",
      "display_name": "Clock",
      "subtitle": "Example tile",
      "glyph": "C",
      "order": 60,
      "tile_qml": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/example/tiles/clock/Tile.qml",
      "page_qml": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/example/pages/clock/Page.qml",
      "qml_generation": 3
    }
  ]
}
```

Rules:

- `tile_qml`/`page_qml` are authoritative. They are absolute `docs/25` paths
  (or fixture-relative paths under the QML root), must stay contained, and
  must end in `Tile.qml`/`Page.qml`.
- Percent escapes (`%`), query strings, and fragments are rejected in QML
  paths. The adapter also verifies the resolved URL remains under
  `Qt.resolvedUrl(qmlRoot)`; the manager-side manifest validator rejects `%`
  in tile/page/icon paths independently.
- The adapter sorts entries by `(order, package_id, tile_id)`; it does not
  rewrite or persist coordinates.
- `qml_generation` is required for a verified reload. It is appended as a
  fragment (`#scourge-gen=<n>`) to the resolved QML URL, changing the QML
  component cache key.
- The loaded tile/page must declare `property int qmlGeneration` equal to the
  manifest's `qml_generation`. If it does not, the adapter shows
  **"activation pending"** on the tile and the page host refuses to open. The
  registry revision alone is never treated as proof that same-URL QML bytes
  changed.
- If a package cannot be reloaded in-process, the honest outcome is
  **installed, activation pending**: refresh the process/QML cache and restart
  AppHomeScreen, or ship a generation-keyed path. Do not present the old QML
  as the new generation.
- A registry revision is polled from `/rw_data/scourge/ui/registry.json`
  (the tests use a throwaway `/rw_data`-shaped fixture). Same-revision edits
  are ignored; only a revision bump replaces the snapshot.

## Tile contract

- Tile root exposes `signal activated()` and paints only inside the dimensions
  the adapter assigns. It has no `x`/`y`/`width`/`height`/`visible` binding.
- The adapter owns the cell position, size, z, visibility, and the capacity
  decision. No tile writes `AppHomeModel`, `updateItemVisible`, a rearrange
  model, `menuPage`, or any OEM grid state.
- The test-only demo tile is deliberately plain QtQuick. Production package
  QML is expected to use the stock theme components; the spike proves the
  placement/lifecycle contract, not visual fidelity.

## Page contract

`AdapterPageHost` is the page from the caller's point of view:

- `open(entry)` / `close()` are idempotent for the same entry.
- `visible: requested && !atOtherApp`; `focus: visible`.
- Owns the `y: 90`, `height: 630`, `z: 2000` viewport and takes its width from
  the declaring home surface (on the car: `isWideScr ? DEVICE_WIDTH :
  ConstantModel.SCREEN_WIDTH`). It does not hardcode 1920 or 1280.
- Owns the full-screen input shield; package content sits above it at `z: 2`.
- Closes on: Back, Home/Star (`homeSeq`/`starSeq` from the external watcher),
  foreground loss (`isAtOtherApp`), system popup, standing driving policy
  (`drivingRestricted`), screen change, Advanced page change, and
  `requestHomeByPP`.
- Driving is a spike-level stand-in only: `drivingRestricted` is a plain local
  flag with no warning UI, no owner acknowledgement and no binding to
  `AppHomeModel.drivingRestriction`. It is **not** the production lifecycle
  (`packages/scourge-ui/.../AdapterPageHost.qml` owns the blocked/confirm
  policy and re-checks it at reveal time). Do not copy this host's driving
  behavior into a manifest path.
- A page load that completes after `close()` can never set `requested` back to
  true. The asynchronous Loader plus `pendingOpen` guard is tested directly.
- Package page content is passive: it exposes `closeRequested` and a
  `qmlGeneration` marker. It does not own the shield or foreground state.

The real Home/Star key is a session-bus event outside QML
(`docs/ui/APP_OVERLAY_CHECKLIST.md`); the spike models the daemon's counter as
`homeSeq`/`starSeq` and the tests drive it. It does not ship the daemon.

## Placement and overflow policy

The test lane uses the stock 306×249 cell rhythm and 12 px gutters with
6 columns wide / 4 narrow and two rows (capacity 12/8). It never participates
in the OEM grid model. Its cells are adapter-owned siblings.

This spike deliberately does **not** implement the production first-free-cell
allocator across the three OEM pages, compaction, or the legacy catalog. It
proves the manifest/tile/page contract and the explicit All Apps fallback; the
production allocator remains `docs/25` §3 work.

- All tiles fit: missing All Apps host is only a **soft warning** — the test
  banner reads "All Apps fallback unavailable — all N tiles fit" (the
  production owner is the Layout soft-warning surface in docs/25 §3).
- A tile would overflow and no All Apps host is available: placement is
  **blocked visibly** (red banner, `BLOCKED: N tile(s) overflow; All Apps host
  missing`). Nothing is silently hidden.
- An All Apps host is available: overflow entries are exposed as
  `overflowEntries` and the adapter-owned `AdapterAllMenus` lane renders them.
  This is not the OEM All Menus grid; it is the same tile delegate on a
  platform-owned surface.
- Production integration must set `allMenusHostAvailable` from the actual
  host discovery result; the spike defaults to `false`.
- Basic home is unsupported for custom tiles and is not part of this spike;
  only Advanced and All Apps are tested.

## Verified generation reload

The offscreen gate rewrites the same `Tile.qml`/`Page.qml` path in place,
bumps `qml_generation` from 1 to 2, and asserts the loaded tile and page report
`qmlBuild == "v2"` and `qmlGeneration == 2`. It then bumps the registry to
generation 3 **without** rewriting the QML and asserts that the tile and page
stay **activation pending** and refuse activation. That negative case is the
important one: a registry revision is not a reload proof.

If the vendor Qt 5 runtime does not honor the generation fragment for a
same-path replacement, do not claim activation. Refresh the process/QML cache
or restart AppHomeScreen; until then the status is installed, activation
pending. A process restart or a generation-keyed package path is the
production fallback.

## Production adoption shape

The spike does not patch any OEM QML. A production integration needs exactly
two anchors; the rest is registry/package deployment:

```qml
// Advanced-home content band (or a page-root anchor).
AdapterContent {
    id: adapterContent
    x: 0
    y: ConstantModel.MENU_BAR_Y          // 90
    width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
    height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y   // 630
    registrySource: "file:///rw_data/scourge/ui/registry.json"
    allMenusHostAvailable: <discovered host availability>
    onTileActivated: function(entry) { adapterPageHost.open(entry) }
}

// Root level, above the home content (and above the AW only in main.qml if
// the Assistant Window must be covered).
AdapterPageHost {
    id: adapterPageHost
    homeModel: AppHomeModel
}
```

The registry remains under `/rw_data/scourge/ui/`; package QML lives under
the `docs/25` `AppHomeScreen/qml_eco3.0/` roots. The package manager remains
the writer of receipts/manifests and the derived registry. The adapter is
read-only with respect to package state.

## Offline test gate

```sh
sh packages/ui-adapter-spike/tests/test_adapter.sh
```

Environment: Qt 6 `qmltestrunner` (default
`/usr/lib/qt6/bin/qmltestrunner`), `QT_QPA_PLATFORM=offscreen`,
`QT_QUICK_BACKEND=software`, `QSG_RHI_BACKEND=software`, Pillow for the image
checks. Screenshots and sidecar go to
`/tmp/opencode/adapter-spike/` by default (override with
`SCOURGE_ADAPTER_OUT`).

The gate renders and asserts:

| Check | Evidence |
|---|---|
| Tile renders at 1920 and 1280 | `tile.png`, `home-wide.png`, `home-narrow.png` |
| Click opens page | `page-wide-v1.png`, `page-narrow-v1.png` |
| Page closes on foreground/system popup/Back/Home/Star/screen/page change | Qt test hooks; screenshot states |
| `open()`/`close()` idempotent; late load never reopens | `openTransitions`/`closeTransitions` assertions |
| Revision + generation reload | v1 -> v2 same path, `qmlBuild == "v2"` |
| Unverified generation stays pending | `pending-wide.png`, no activation |
| No drawing above y=90 | every 720-px screenshot's top 90 rows are the status-bar stand-in |
| All Apps surface at 1920/1280 | `allapps-wide.png`, `allapps-narrow.png` |
| Overflow blocks only without an All Apps host | `blocked-wide.png`, `blocked-narrow.png`, `routed-narrow.png` |

The pixel checks are deliberately coarse (status-bar rows, tile face, banner
colors, page accent) so they prove paint/geometry without pretending to be a
visual-fidelity test.

### Real-registry mode

`python3 tools/vm/tests/test_adapter_real_registry.py` (or
`SCOURGE_ADAPTER_REGISTRY=<staged root> sh packages/ui-adapter-spike/tests/test_adapter.sh`)
runs the same adapter QML against what an install actually produces. The test
installs the Tweaks host and Reboot into a disposable `SCOURGE_ROOT` with the
real manager, then stages the published `/rw_data/scourge/ui/registry.json`
plus the installed `AppHomeScreen/qml_eco3.0` tree. `tst_real_registry.qml`
asserts the registry schema/revision/manifests load, no `non-conforming QML
path` error, both tiles are activation-ready, both pages open, `qml_generation`
equals the property the installed QML declares, and `allow_driving` is true for
Tweaks and Reboot. It skips when the manager binaries or Qt 6 are absent.

No OEM QML is read: the stock component face (`QText`, `Q_ThemeImage`,
`QPopupAnimationItem`, `QVerticalButton`, `QHMI_ToggleButton`) is a first-party
stub in `tests/real-registry/support/common/`, and the vendor constants are
replaced with literals in the throwaway copy only.

## External stock-init VM

The external stock-init VM was available and was used for authentic UI
reference on 2026-12-09. It booted the firmware's own userland and captured:

```text
/tmp/opencode/adapter-spike/vm/home.png
/tmp/opencode/adapter-spike/vm/setup.png
/tmp/opencode/adapter-spike/vm/radio.png
/tmp/opencode/adapter-spike/vm/navigation.png
/tmp/opencode/adapter-spike/vm/screenshots.json
```

Those are stock screenshots, not adapter screenshots. The stock `docs/25`/VM
assumption is a read-only `/app`; a throwaway test unit could be remounted
read-write, but it has **no `qmlscene`/`qml` binary, no compiler, and no Qt
development headers**. Rendering the spike without patching the shared OEM
`QHMI_HomeScreenMain_Advanced.qml` is therefore blocked in this image. That
patch is intentionally out of scope for the spike.

Runbook for a test image that has a vendor Qt 5 QML launcher (or a test-only
probe binary):

1. Boot the external VM headless with a throwaway `RUN` directory and a fresh
   overlay (`FRESH=1 HEADLESS=1`).
2. `mount -o remount,rw /` in the unit, then copy this package's `qml/` tree
   and `tests/fixtures/rw_data/scourge/ui/registry.json` into a test-only
   directory (or `/app/share/AppHomeScreen/adapter-spike/`). Do not modify the
   OEM QML.
3. Launch the test host with the vendor runtime:
   `XDG_RUNTIME_DIR=/var/run/user/root WAYLAND_DISPLAY=wayland-0
   QT_QPA_PLATFORM=wayland LD_LIBRARY_PATH=/app/lib
   QT_WAYLAND_SHELL_INTEGRATION=ivi qmlscene AdapterHome.qml`.
4. Capture with the VM's `tools/shot.py`; keep the `shot.txt` sidecars and
   guest audit with the images.
5. If the launcher is absent, the correct result is the blocker reported
   above: authentic stock UI evidence plus "adapter not VM-rendered", not a
   fabricated adapter screenshot.

## Limits / next steps

- No package-manager manifest writer yet; this spike consumes a registry
  projection and does not install packages.
- No signature/trust decision on package QML beyond the path containment and
  generation handshake; production must tie this to the manager's receipt.
- No stock theme components, beep, localization, or 26-language coverage in
  the demo tile/page.
- No car validation. The next gate is a car-authorized test image or Mode C/Qt
  VM run with the two anchors above, then the car.
- The external VM's screenshots are local-only and must not be committed.
