# Tweaks settings page — 25-finding acceptance

Scope: the shipped `tweaks` adapter page and its five standard delegates. Evidence
is the offline Qt 6 gate in this directory plus its screenshots; it is **not**
vendor Qt 5.4.1, manager, bridge, VM or car evidence. Screenshots are written to
`/tmp/opencode/tweaks-redesign/{1280,1920}/` and are never committed.

Status legend:

- **fixed** — implemented and covered by an offline test/screenshot.
- **documented limitation** — implemented as far as the confirmed stock API or
  contract allows; the remaining gap is named and deliberately not claimed.
- **deferred** — not implemented; reason and next step named.

| # | Finding | Status | Implementation | Evidence |
|---|---|---|---|---|
| F1 | Toggle delegate contract made default-on visible and flippable | fixed | `Toggle.qml` declares `control`; `ControlRow.qml` assigns `value` before `control` and guards every optional property | `test_default_on_toggle_flips_off_and_on`, `test_row_grid_does_not_overlap`; `page.png` |
| F2 | Timer only while visible; model rebuilt only on `state_revision`; no `controls.slice()` | fixed | `Page.qml` timer `running: visible…`; `applyRegistry()` rebuilds only on revision change; values update in place | `test_same_revision_keeps_the_row_model`, `test_default_on_toggle_flips_off_and_on`; `page.png` |
| F3 | Rows grouped by descriptor `group`, not interleaved | fixed | `flattenRegistry()` sorts by group rank and builds one header per group | `test_grouped_rows_and_count`; `page.png`, `page-bottom.png` |
| F4 | One-line descriptions; height from content | fixed | `ControlRow.qml` renders `description` at 33 px and adds the state line only when it has text | `test_descriptor_metadata_is_rendered`; `page.png` |
| F5 | Controls derive from stock touch components, not a bare MouseArea | fixed | Toggle/Slider are `QItem`; Select/Timezone/Action are `QHMI_ToggleButton`. The car `QItem` is base-only, so Toggle owns a disclosed input MouseArea (press/release/beep) and the slider track owns a drag MouseArea inside its `QItem` | `test_default_on_toggle_flips_off_and_on` (car-accurate stub + beep); static checks; `slider.png`, `page.png` |
| F6 | `ConstantModel` font sizes, line height, wrap/elide | fixed | Page 48/39/33, row 39/33, popup 39 with 45 px line height; `elide` on all single-line text | `tests/test_qml.sh`; `page.png`, `confirm-long.png` |
| F7 | Theme roles and a day/night page surface; no hardcoded palette | fixed | `HomeThemeHelper` roles throughout; the page paints its 630-band `tweaksBackground` from `GENERAL_COLOR_BRIGHT_GREY` / `GENERAL_COLOR_BLACK_HMC` via `dayLightSuffix`; the adapter owns the clipped viewport/focus/input shield and only supplies a fallback background | `test_page_background_day_night`; `page.png`, `page-night.png`; the Qt test does not instantiate the production host |
| F8 | Timezone/select open an in-page picker with selected state and cancel | fixed | `openPicker`/`pickerSelect`/`pickerBack`/`closePicker`; region→zone for timezone; outside tap and Cancel close | `test_timezone_picker_region_then_zone`, `test_timezone_picker_cancel_keeps_value`, `test_select_picker`; `picker.png` |
| F9 | Real slider track/thumb, ± hit areas, step snapping, seconds formatting | fixed | `Slider.qml` `QItem` root, rail/fill/thumb, ± `QHMI_ToggleButton` hit areas, `snapValue`, `formatValue` (`2.0 s`); press/move/release commits and beeps. `QEnlargedButton` was not adopted because its per-tree API/visual is unconfirmed | `test_slider_steps_seconds_and_click`, `test_slider_real_drag_and_beep` (asserts `EVT_HOME_SOUND_BEEP_PLAY`); `slider.png`, `drag.png` |
| F10 | Action confirm is a stock popup with body/OK/Cancel and refresh survival | fixed | `Page.qml` page-level confirm card, 0.7 dim, `confirm` body, OK left/Cancel right, outside tap cancels; seven-line/630-band clamp | `test_action_confirm_body_and_ok`, `test_action_confirm_cancel_and_danger`, `test_confirm_long_copy_clamps`; `confirm.png`, `confirm-danger.png`, `confirm-long.png` |
| F11 | Per-row busy/error plus a page banner, no silent no-op | fixed | `rowStates`/`failedIntents` maps, immediate rollback (including an undefined previous value), row error line, banner Retry replays one failed row per tap (same-revision writes must serialize); service lock disables delegates | `test_row_error_and_retry`, `test_two_row_retry_replays_each_failure`, `test_delayed_read_rollback_restores_default`, `test_service_lock_blocks_writes`; `row-error.png`, `service-locked.png` |
| F12 | Tile icon `id` and label anchored below it | fixed | `Tile.qml` has `id: icon`; the label uses `verticalCenter: icon.bottom` with offset 38 and `TweaksText.tr("Tweaks")` with the QText default `HomeThemeHelper.normalTextColor` (gray, matching SCOURGE/Battery/Reboot); the blue identity is the day/night icon asset | `test_tile_label_below_icon_and_day_night`; `tile.png` |
| F13 | Tile day/night icon selection, not an always-night accent | fixed | `dayMode` from `AppHomeModel.dayLightSuffix` selects `assets/tweaks_icon_d.png`/`_n.png` | `test_tile_label_below_icon_and_day_night`; `tile.png` |
| F14 | Loading state before the registry arrives | fixed | `registryState: idle/loading/ok/empty/error`; `stateText` renders loading/empty | `test_loading_state`, `test_empty_registry`; `loading.png`, `empty.png` |
| F15 | Scrollbar visible only on overflow | fixed | `Q_StraightScrollBar_Opt` bound to list content/height with `visible: contentHeight > height` | `test_touch_targets_and_scrollbar`, `test_scrollbar_hidden_without_overflow`; `page-bottom.png`, `short.png` |
| F16 | Close button stock 78 px height, beep, press state, proper affordance | documented limitation | Stock `QHMI_ToggleButton` at `APP_HOME_POPUP_BUTTON_HEIGHT` (native press/beep); the reports confirm stock close controls use text labels, but no confirmed close glyph key exists, so the label is `Close`/localized text | `test_close_button_requests_close`, `test_touch_targets_and_scrollbar`; `page.png`, `localized.png` |
| F17 | Package/group identity kept visible | fixed | Group header plus `packagesText` on the right; multi-package groups keep the package ids joined with `·`, not a count that drops them | `test_grouped_rows_and_count`, `test_multipackage_group_keeps_ids`; `page.png`, `multipkg.png` |
| F18 | Page chrome localized with `getDefineLocalize` + `textUpdate` | documented limitation | `TweaksText.qml` singleton `tr()` reads `textTick` (bound to `AppHomeModel.textUpdate`); count nouns use `tr("setting(s)")`/`tr("action(s)")` with an English fallback; unknown keys fall back to English. The mechanism is tested but the vendor 26-language catalog and real plural rules (pl/ru) are not supplied here; descriptor titles/descriptions stay package-provided | `test_localized_chrome_reevaluates`; `localized.png`; new vendor keys need all 26 ts files |
| F19 | Dependency gating for `auto-dst.zone` and `disclaimer.timeout` with a hint | fixed | Page-local `dependencies` map; dependent row dims/disables and shows the translated hint; generic `depends_on` documented as a contract revision | `test_dependency_gating`, `test_disclaimer_dependency_pair`; `dependency.png`, `dependency-disclaimer.png`; `docs/26-ui-contributions.md` §5 |
| F20 | Destructive actions in Diagnostics; verb label and warning copy | fixed | `night-mode.*` actions are in `Diagnostics`; page `actionVerb()` verbs; row warning line from `confirm`; descriptor `danger: true` | `test_descriptor_metadata_is_rendered`; `page-bottom.png` |
| F21 | Count copy “N settings · M actions” | fixed | `buildCountText()` localizes singular/plural and emits the count | `test_grouped_rows_and_count`; `page.png` |
| F22 | Content width adapts at 1280/1920 | fixed | `contentWidth = min(width - 48, 1400)`, centered; same page passes both widths | `test_grouped_rows_and_count`, `test_row_grid_does_not_overlap`; screenshots at both widths |
| F23 | Two-column row grid; label never overlaps the trailing control | fixed | `ControlRow.textWidth = width - gutters - trailingWidth - 24`; loader starts after the text column | `test_row_grid_does_not_overlap`; `page.png`, `slider.png` |
| F24 | Dead props removed; unknown kind gets a visible fallback row | fixed | Removed unused `zones`, `pickerRegion`, `groupingOf`; `ControlRow` renders `Unsupported: <kind>` | `test_unknown_kind_fallback`; `unknown.png` |
| F25 | Remove 14 px card chrome; use flat stock dividers | fixed | `ControlRow` is a flat 108 px row with a `co_bg_list_line_m` divider; no radius/card chrome | static `reject 'radius:'`; `page.png`, `page-bottom.png` |

Counts: **23 fixed**, **2 documented limitations** (F16, F18), **0 deferred**.

## What this table does not prove

- Vendor Qt 5.4.1 behavior of `QItem`, `QHMI_ToggleButton`, `QText`,
  `Q_ThemeImage` or `HomeThemeHelper`.
- The package-local `QVerticalButton`/`Q_StraightScrollBar_Opt` on the car:
  the test exercises the first-party copies, but their look against the real
  `co_bg_popup_*` slices and theme is still a VM/car check.
- The manager registry writer, the core bridge, signing/sigfree/migration or a
  car install.
- Full 26-language coverage or real plural rules (pl/ru). The stub translates
  one close string and the count nouns; the production ts entries and plural
  forms are a vendor/package task.
- The production `AdapterPageHost` background/ownership split. The Qt test
  renders the page alone over a test root; it does not instantiate the host.
- A real VM render. See `tests/vm-render/README.md`; that pass is pending.
