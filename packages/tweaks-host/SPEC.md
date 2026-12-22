# SPEC — Tweaks host (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

Car-tested (Tweaks host scope, 0.1.4, 2026-12-18): the installed 0.1.2
package emitted `ReferenceError: TweaksText is not defined` from
`ControlRow.qml` and `Tile.qml`; both now import `"."` and
`tests/test_qml.sh` pins it. The 0.1.4 host build was upgraded from 0.1.3
through managed `scourge-pkg plan/apply`, AppHomeScreen restarted through
AppLauncher with no reboot, and a 10-minute DLT/CPU window on the car showed
zero TweaksText/reference errors, rendered tile/page/controls, one
Tweaks/Reboot tile, and ~14% AppHomeScreen CPU (14.1% cumulative, 13.8% over
a 10 s sample). This is host-scope evidence, not a general package/car
validation. The separate debloat/DLT packages remain WIP/potentially unstable
(all-seven debloat clean boot is not validated; `systemd-tune` is BREAKS UI
LOAD — DO NOT USE); see `docs/38-installation-and-migration.md` for
installation and migration.

**Status: WIP. Offline/plan/apply/host-Qt tests pass; the Tweaks host 0.1.4
scope was car-tested on 2026-12-18 (see README). The separate debloat/DLT
packages remain WIP/potentially unstable; all-seven debloat clean boot is not
validated and `systemd-tune` is BREAKS UI LOAD — DO NOT USE. The legacy USB
routes are deprecated for new installs; `docs/38-installation-and-migration.md`
is the install/migration entry point.**

- Package id `tweaks`, schema 2, class `app`, scope `package`, lineage
  `scourge.tweaks`; provides `ui.host.tweaks@1` and requires `tweaks.core@1`.
- Installs the adapter tile/page, the fixed `ControlRow`/`TweaksText`
  components, the five standard delegates, `qmldir` and both first-party icons
  under the package's `scourge-packages/tweaks/` component and HomeScreen
  paths.
- One `ui.tiles` entry; no `ui.contributions` of its own. The page consumes
  the descriptors' `group`, one-line `description` and action-only `danger`
  fields without adding contract surface. One group header is rendered per
  `group`, with the owning package id at the right; actions live in
  `Diagnostics`, and `night-mode.release` carries `danger: true`.
- Runtime GET `/control/<id>` hints (no `ui.contributions@1` schema change):
  an optional `options` array is kept per control and preferred by the select
  picker and the select button label over descriptor static fallback options;
  an optional multi-line
  `metadata` string is rendered under a row's extra line (row height grows,
  no hint/error/locked change). After a successful `dlt.context` or
  `dlt.level` apply the page refreshes both DLT controls so level and metadata
  update together. `Tile.qml` and `ControlRow.qml` import `"."` so the
  directory `qmldir` `TweaksText` singleton resolves on the car Qt 5.4.1 and
  in the offline Qt 6 test tree.
- Reads the manager-published docs/26 registry
  (`/rw_data/scourge/ui/registry/tweaks.json`, derived from installed receipts)
  and the installed timezone catalog under
  `/rw_data/scourge/packages/<id>/ui/`. The host reads the registry, never a
  package-supplied URL or package file directly. The manager registry
  `state_revision` is the apply handshake; the core's `/control`
  `state_revision` is its own read/liveness counter and is never sent as the
  registry generation.
- Manager plan/apply is exercised by
  `packages/common/test_tweaks_platform_plan.py`.
- Host scope car-tested at 0.1.4 (2026-12-18), limited host-scope evidence;
  the separate debloat/DLT packages remain WIP/potentially unstable. See
  `docs/38-installation-and-migration.md` for installation/migration.

## Page design

- Stock-looking, flat settings list: one 108 px row per control, a 2 px
  `co_bg_list_line_m` divider, group headers with package identity and no
  rounded card chrome. Text column width is
  `rowWidth - gutters - trailingWidth - 24`, so it never runs under the
  control.
- Type: page title 48, row title 39, description 33, slider/popup labels 39,
  picker rows 33; one-line text elides. Content width is
  `min(pageWidth - 48, 1400)`, centered at 1280 and 1920.
- The page paints `tweaksBackground` with
  `ConstantModel.GENERAL_COLOR_BRIGHT_GREY` (day) /
  `GENERAL_COLOR_BLACK_HMC` (night), selected by
  `AppHomeModel.dayLightSuffix`. No stock page-background key is confirmed in
  the UI reports; the token pair is the deliberate fallback. Theme text and
  accents come from `HomeThemeHelper`.
- The tile label follows the stock Battery/Reboot baseline
  (`anchors.verticalCenter: icon.bottom`, offset 38) and uses the QText
  default `HomeThemeHelper.normalTextColor` (gray), matching
  SCOURGE/Battery/Reboot. The blue identity is the icon asset: both the day
  and night icons are #2F6FED.
- The apply bridge first POSTs the docs/26 JSON. If the car's QML network
  stack returns status 0 (observed on the target), a **value** apply replays
  the same JSON as `GET /v1/apply?payload=<urlencoded JSON>`; `tweaks-core`
  accepts both forms and the manager capability bridge still authorizes the
  write. Actions are not replayed automatically because their result may be
  ambiguous; the row shows the error instead.
- Controls are stock-based: toggles on `QItem` with `co_btn_check_*` images;
  select/timezone/action/close/retry on `QHMI_ToggleButton`; slider on `QItem`
  with a real rail/thumb, ± hit areas, `min`/`max`/`step` snapping and a
  seconds label. The car `QItem` is base-only, so Toggle supplies its own
  input MouseArea, press/cancel calls and beep; no control is implemented as a
  bare MouseArea. Disclosed first-party MouseAreas live inside the Toggle and
  the slider track's `QItem`.
- `QVerticalButton` and `Q_StraightScrollBar_Opt` are package-local first-party
  fallbacks because the car's AppHomeScreen tree does not ship them. The panel
  uses `Q_ThemeImage` 3-slice assets; the scrollbar uses `HomeThemeHelper`
  colors. No palette is hardcoded.
- Select/timezone open an in-page picker (region then zone; selected check and
  accent, Back at zone level, Cancel/outside tap). Actions open a stock-style
  confirm card: `confirm` is the body (39 px, max seven 45 px lines, elided and
  capped to the 630 band), OK left, Cancel right, outside tap cancels. Both
  overlays are page state and survive a registry refresh by id; they close on
  page close/foreground loss.
- Per-row `busy`/`error` is page-level (`rowStates`). A failed write rolls the
  optimistic value back, shows the row error and a banner with Retry. Actions
  expose no value and are not polled. Two dependency hints are page-local:
  `auto-dst.zone` requires `auto-dst.enabled`, `disclaimer.timeout` requires
  `disclaimer.enabled`; a generic `depends_on` is not in `ui.contributions@1`
  and needs a contract/schema revision (docs/26 §5).
- Page chrome is localized through `TweaksText.tr()`:
  `TranslationsModel.getDefineLocalize(label)` plus a `textTick` bound to
  `AppHomeModel.textUpdate`, with an English fallback for unknown keys.
  Descriptor titles/descriptions remain package-provided. Count nouns use the
  English singular/plural fallback; true plural rules (pl/ru) need vendor `ts`
  entries. Adding new page strings to the vendor catalog requires all 26 `ts`
  files; this is not a full-coverage claim.

## Verification

```sh
sh tests/test_qml.sh
python3 tests/test_options_hash.py
sh tests/qt/test_page.sh
python3 packages/common/test_ui_contributions.py
python3 packages/common/test_manifest_conformance.py
python3 packages/common/test_tweaks_platform_plan.py
python3 scripts/policy_check.py all
```

`tests/qt/test_page.sh` is an offscreen host-Qt-6 gate at 1280 and 1920 with
first-party stubs and a loopback fixture; it fails on `QWARN`/assignment/type/
reference errors and writes local screenshots under
`/tmp/opencode/tweaks-redesign/`. `tests/qt/ACCEPTANCE.md` maps F1–F25.
`tests/vm-render/README.md` is the pending external stock-init VM runbook; the
VM/vendor-Qt 5.4.1 passes have not been run. The host package has the
2026-12-18 0.1.4 car pass recorded at the top. The page remains passive:
`qmlGeneration`, `entry`, `pageHost`, `closeRequested()`. The page owns the
630-band surface (day/night tokens); the adapter owns the clipped viewport,
focus and input shield and provides a fallback background.

- The host tile and its ten controls carry `allow_driving: true`; the host
  does not park-lock the page. Migration/install remains parked-gated.


- The Tweaks page group order includes `Debloat` between `Updates` and
  `Diagnostics`; debloat plugin toggles use the standard contribution row
  delegate (no package QML or host patch beyond this order entry).
