# Tweaks page — external stock-init VM render pass

Status: **pending**. This is a runbook for the lab-only render check. No VM run
was performed for this checkpoint, and no OEM QML or OEM screenshots are
committed. Do not treat this document as vendor-Qt, manager, bridge or car
evidence.

The offline gate (`../qt/test_page.sh`) runs host Qt 6 with first-party stubs.
This pass asks the different question: does the same page render and behave on
the authentic stock `AppHomeScreen` stack in the external VM described by
`docs/24-reference-vm.md` and `tools/vm/RUNBOOK.md` §"Stock AppHomeScreen
research (Mode C, WIP)"?

## 1. Prerequisites

- The owner's own firmware package and the external stock-init VM checkout
  (docs/24). None of it is vendored here.
- A built `packages/tweaks-host/out/usb/payload/qml/...` tree and its
  `manifest.json` payload hashes.
- The stock `AppHomeScreen` QML tree from that package, including
  `HomeScreen/QHMI_HomeScreenMain_Advanced.qml` and the `qml_eco3.0` (or
  `qml_new2.0`) tree the VM actually loads.
- `sha256sum`, `scp`/9p, and the VM's `run_and_capture.sh`/QMP capture path.
- A disposable VM overlay. Never edit the owner's only QML tree in place.

## 2. Record the stock Advanced QML hash

The exact stock hash is firmware-package-specific, so it is recorded locally and
**not committed**:

```sh
STOCK_ROOT=/path/to/external/stock-init-checkout
STOCK_QML="$STOCK_ROOT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
sha256sum "$STOCK_QML" | tee /path/to/local-captures/tweaks-stock-advanced.sha256
```

Also record the actual tree variant loaded by the VM (`qml_eco3.0` or
`qml_new2.0`) and the AppHomeScreen binary hash. If the hash differs from the
one in your own input tree or from the previous run, stop: docs/09's hash-gate
rule applies. Do not patch a tree whose identity changed.

## 3. Patch/overlay steps

1. Build the page and tile from the repo (`sh scripts/build_payload.sh`), then
   verify every payload hash against the `manifest.json` payload entries
   before copying anything.
2. Work in a disposable guest overlay. Copy or bind-mount only the first-party
   files to their fixed destinations:
   - `component/scourge-packages/tweaks/{Tile,ControlRow,TweaksText}.qml`
   - `component/scourge-packages/tweaks/controls/{Toggle,Slider,Select,Timezone,Action}.qml`
   - `HomeScreen/scourge-packages/tweaks/Page.qml`
   - the two `assets/tweaks_icon_{d,n}.png` files and `qmldir`.
3. Add the adapter tile entry/page contribution as a **lab overlay** for the
   render, or load `Page.qml` from a test-only component. Do not modify the
   stock Advanced QML in the repository or in the only guest copy; keep the
   stock hash from step 2 unchanged.
4. Confirm the guest loaded the overlay files (not a cached copy): compare
   `sha256sum` of the guest files with the manifest entries and note the
   AppHomeScreen restart time in the capture log.
5. Stage the theme. The stock VM may need PNG placeholders under
   `/tmp/new_gui/<variant>/<brand>/{day,night}`. If placeholders are used, every
   capture must be labelled **placeholder theme**; it is not a stock UX
   fidelity claim.

## 4. Registry and layout placement

The page reads:

- registry: `/rw_data/scourge/ui/registry/tweaks.json` (manager-shaped
  `ui.contributions@1`, with `state_revision` and `descriptors`);
- timezone catalog:
  `/rw_data/scourge/packages/<id>/ui/<options_file>`;
- values: `http://127.0.0.1:8091/control/<id>`;
- writes: `http://127.0.0.1:8091/v1/apply` (loopback bridge).

For a render-only pass, place a copy of the fixture registry and a timezone
catalog in the guest and run `../../qt/fixture_server.py` **inside the guest**
(or forward the guest's loopback) at `127.0.0.1:8091`. The page hardcodes the
loopback address; a host-only server is not reachable from the page unless the
VM forwards it. Set the registry `state_revision` to a fixed lab value and
record it in the capture notes.

The page owns the 630-band surface (day/night tokens). The adapter owns the
clipped viewport (y=90, height=630), focus and input shield and provides a
fallback background. Keep that split: the page only exposes `qmlGeneration`,
`entry`, `pageHost` and `closeRequested()`.

## 5. Restart, trigger and capture

1. Restart the AppHomeScreen process after staging the overlay (or restart the
   VM); do not hot-patch a running QML engine.
2. Trigger the Tweaks tile from the launcher. If the tile is not placed in the
   launcher for the lab overlay, load the same page through the lab component
   and state that in the notes.
3. Capture full frames at 1280 and 1920 (or the wide 1920 layout), plus the
   picker, confirm, dependency and row-error states if the backend fixture is
   present.
4. Capture day and night (`AppHomeModel.dayLightSuffix` / the stock day-night
   control). Verify the page surface switches with the theme and that the text
   remains readable.
5. Record: stock Advanced hash, AppHomeScreen hash, overlay file hashes,
   registry revision, fixture version, capture time, theme/placeholder status,
   and every failure. Store captures under the external checkout, never in this
   repository.

## 6. Missing-backend limitation

Without the core and its loopback bridge, the page cannot read real values or
apply writes. A fixture can prove layout, grouping, day/night, picker, confirm
and error banners with synthetic data, but it cannot prove:

- the manager's registry generation or ownership checks;
- the core's `state_revision`, value validation or apply semantics;
- the bridge's capability minting on `/run/scourge/control.sock`;
- a real car install.

If the fixture is absent, value reads fail. After three consecutive failures
the page shows "Tweaks service unavailable — changes are locked." and refuses
writes before any POST. Until a value-bearing read succeeds, `stateRevision`
stays empty, so an attempted write only shows "Refreshing control state…" and
does not produce a row error or a Retry banner. Row error plus Retry require a
bridge response (HTTP error or rejection), not merely an absent backend. That
degraded state is not a successful backend pass.

## 7. Exit criteria for this pass

- Stock Advanced QML hash recorded and unchanged before/after the overlay.
- Guest overlay files match the manifest hashes.
- Day and night frames at both widths show grouped rows, count copy, picker,
  confirm and readable text.
- The backend limitation is written into the capture notes.
- Any mismatch stops the run and is reported; it is not worked around.

Until this run happens, the honest status remains: **offline Qt 6 only; vendor
Qt 5.4.1 / VM / car pending**.
