# Tweaks host (WIP)

**Status: WIP. The 0.1.4 host build is car-tested on 2026-12-18 in the
Tweaks host scope.** The installed 0.1.2 package emitted
`ReferenceError: TweaksText is not defined` from ControlRow and Tile;
`ControlRow.qml` and `Tile.qml` now import `"."` and `tests/test_qml.sh`
pins that rule. The 0.1.4 host keeps the stock grey `QText` title
(`HomeThemeHelper.normalTextColor`, matching SCOURGE/Battery/Reboot) and
ships #2F6FED blue day/night icon assets. On the car: the managed
`scourge-pkg plan/apply` upgrade (0.1.3 -> 0.1.4) succeeded, AppHomeScreen
restarted through AppLauncher with no reboot, 10 minutes of DLT showed zero
`TweaksText`/reference errors, the tile and page controls rendered, one
Tweaks/Reboot tile appeared, and AppHomeScreen CPU measured ~14% (14.1%
cumulative, 13.8% over a 10 s sample). The separate debloat/DLT
packages remain WIP/potentially unstable (see their own README/SPEC).**

Settings host for the split Tweaks packages. The package exposes one adapter
tile and one page; the page renders standard `ui.contributions@1` delegates and
calls the docs/26 control API. It never patches shared HomeScreen QML.

- package id: `tweaks` (schema 2, class `app`, scope `package`)
- host capability: `ui.host.tweaks@1`; requires `tweaks.core@1`
- tile/page: `.../component/scourge-packages/tweaks/Tile.qml`,
  `.../HomeScreen/scourge-packages/tweaks/Page.qml`
- control endpoint: `http://127.0.0.1:8091/control/<id>`
- apply transport: POST `/v1/apply`; on status 0 a value apply replays the
  same JSON as `GET /v1/apply?payload=<urlencoded JSON>` (the car's QML stack
  has been observed to fail the POST while GET works); actions are not
  replayed automatically. The bridge `state_revision` is the manager registry
  generation (`registryRevision`), not the core's `/control` read counter.
- tile label: stock Battery/Reboot baseline with the QText default
  `HomeThemeHelper.normalTextColor` (gray), matching SCOURGE/Battery/Reboot;
  the blue identity is the day/night icon asset (#2F6FED)
- registry: `file:///rw_data/scourge/ui/registry/tweaks.json` (the manager
  registry writer is a later lane)
- timezone catalogs: `file:///rw_data/scourge/packages/<id>/ui/<options_file>`
- driving: the tile and all ten controls carry `allow_driving: true`; the
  owner requires Tweaks to remain adjustable while moving. Migration/install
  remains parked-gated.
- status: WIP; 0.1.4 host build car-tested 2026-12-18 (see top); separate
  debloat/DLT packages remain WIP/potentially unstable

The page groups the registry by the descriptor `group` (one stock-looking
header per group, package id at the right), renders the one-line
`description` under each title and sizes the text column against the trailing
control so the two never overlap. Colors come from `HomeThemeHelper`, chrome
from `Q_ThemeImage`/`QHMI_ToggleButton` and sizes from `ConstantModel`, so
day/night follows the head unit. The page paints its own 630-band surface from
`GENERAL_COLOR_BRIGHT_GREY`/`GENERAL_COLOR_BLACK_HMC`; the adapter host owns the
clipped viewport (y=90, height=630), focus and input shield and provides a
fallback background. The page only requests close.

Standard delegates: toggle, slider, select, timezone, action. The component
directory ships a `qmldir` for the fixed `ControlRow` import; no arbitrary
package QML is loaded.

Dynamic GET hints are additive: `GET /control/<id>` may include `options`
(used by select pickers and select button labels ahead of descriptor static
options) and `metadata`
(multi-line row detail rendered under the hint/error line). `dlt.context` and
`dlt.level` refresh both rows after a successful apply. This keeps the
`ui.contributions@1` contract and existing delegate contract unchanged.

The page supplies its own day/night surface (`tweaksBackground`) from
`ConstantModel.GENERAL_COLOR_BRIGHT_GREY` / `GENERAL_COLOR_BLACK_HMC`, selected
by `AppHomeModel.dayLightSuffix`, so the adapter's dark band cannot put the day
palette on a night background. No stock page-background key is confirmed in the
UI reports; the token pair is the deliberate fallback. The adapter still owns
the viewport, focus and input shield.

Page chrome goes through the first-party `TweaksText.tr()` singleton: it calls
`TranslationsModel.getDefineLocalize(label)` and falls back to English when the
key is unknown. The singleton exposes `textTick` bound to
`AppHomeModel.textUpdate`, so every calling binding re-evaluates on a language
switch. Descriptor titles and descriptions stay package-provided; adding a new
page string to the vendor catalog still requires edits to all 26 `ts` files.
Count nouns use the English singular/plural forms as a fallback; true
plural rules (pl/ru) are a vendor `ts` task. This is not a full 26-language
claim.

Long descriptor copy and long zone names are bounded: the confirm body is
capped at seven lines (45 px line height) and to the 630 band, with `elide`; the
selected timezone/select value and every picker row use a first-party elided
`QText` over the stock 3-slice button.

The interaction layer is stock-based; the car `QItem` is base-only, so the
Toggle's input/beep surface and the slider's rail/thumb and drag surface are
first-party and disclosed. Toggles derive from `QItem` and draw the
`co_btn_check_*` icon pair; select, timezone, action, close and
retry use the 3-slice `QHMI_ToggleButton`; the slider is a `QItem` with a real
rail, a snapped thumb, ± hit areas and a seconds label (`2.0 s`). The popup
panel and scrollbar are package-local first-party fallbacks because the car
tree lacks the vendor components. A timezone
opens a region→zone picker, a select opens its option list, and an action opens
a stock-style confirm card whose body is the descriptor `confirm` (OK left,
Cancel right, outside tap cancels). Both overlays are page state: they are
re-resolved by id across a registry refresh and close on foreground loss.

Per-row pending/error state is page-level (`rowStates`). A status-0 value POST
is retried once as the GET payload form before the row is marked failed; an
action is never replayed automatically. A failed bridge write then rolls the
optimistic value back, shows the row error and offers Retry in the page banner;
a write is never a silent no-op. Two dependency hints are
page-local: `auto-dst.zone` requires `auto-dst.enabled` and
`disclaimer.timeout` requires `disclaimer.enabled`; the dependent row stays
visible, dims and explains why. `ui.contributions@1` has no `depends_on`, so a
third pair or a generic dependency needs a contract change (docs/26 §5).

```sh
sh scripts/build_payload.sh
sh tests/test_qml.sh
python3 tests/test_options_hash.py
sh tests/qt/test_page.sh
python3 packages/common/test_ui_contributions.py
python3 packages/common/test_manifest_conformance.py
python3 packages/common/test_tweaks_platform_plan.py
python3 scripts/policy_check.py all
```

`tests/qt/test_page.sh` runs the shipped page offscreen on host Qt 6 at 1280
and 1920 against first-party stubs and a loopback fixture serving these
descriptors. It covers the grouped rows, default-on toggle, slider
steps/seconds/drag, timezone and select pickers, confirm body/OK/Cancel,
dependency gating, per-row errors with Retry, loading/empty/error/service
states, the close handshake, the day/night page surface, one translated
chrome string that re-evaluates on `textUpdate`, the seven-line confirm clamp,
long-zone elision, touch targets/scrollbar and the unknown-kind fallback. The
run fails on any `QWARN`, assignment, type or reference warning, and writes
`page`, `page-night`, `localized`, `slider`, `picker`, `confirm`,
`confirm-danger`, `confirm-long`, `timezone-long`, `dependency`, `row-error`,
`unknown` and state screenshots under `/tmp/opencode/tweaks-redesign/`. It does
not prove vendor Qt 5.4.1, the manager, the bridge, a VM or a car install.

`tests/qt/ACCEPTANCE.md` maps all 25 findings to files, tests and screenshots
and states the residual limits. `tests/vm-render/README.md` is the pending
external stock-init VM render runbook; the VM pass has not been run.

The manifest is `manifest.json`; the provider plan/apply path is exercised by
`packages/common/test_tweaks_platform_plan.py`.

Regenerate the pinned manifest hashes after changing payload bytes:

```sh
python3 packages/common/test_tweaks_platform_plan.py --write-manifests
```

The host tile and all ten controls set `allow_driving: true`; the owner
explicitly wants Tweaks usable while moving. Migration/install remains
parked-gated.
