#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TS3 static host contract checks; Qt runtime/vendor 5.4 validation is the
# separate tests/qt gate. Negative checks are explicit because `set -e` does
# not fail on a `! grep` list.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HERE="$ROOT/tests"
Q="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0"
PAGE="$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
ROW="$Q/component/scourge-packages/tweaks/ControlRow.qml"
TILE="$Q/component/scourge-packages/tweaks/Tile.qml"
CONTROLS="$Q/component/scourge-packages/tweaks/controls"
TOGGLE="$CONTROLS/Toggle.qml"
SLIDER="$CONTROLS/Slider.qml"
SELECT="$CONTROLS/Select.qml"
TIMEZONE="$CONTROLS/Timezone.qml"
ACTION="$CONTROLS/Action.qml"
TEXT="$Q/component/scourge-packages/tweaks/TweaksText.qml"
QD="$Q/component/scourge-packages/tweaks/qmldir"
QITEM="$HERE/qt/support/common/QItem.qml"
QV="$Q/component/scourge-packages/tweaks/QVerticalButton.qml"
QSB="$Q/component/scourge-packages/tweaks/Q_StraightScrollBar_Opt.qml"
QT="$HERE/qt"

fail() { echo "FAIL: $*" >&2; exit 1; }
check() { grep -q "$1" "$2" || fail "missing '$1' in $2"; }
reject() { if grep -Eq "$1" "$2"; then fail "unexpected '$1' in $2"; fi; }
code() { grep -v '^[[:space:]]*//' "$1"; }
reject_code() { if code "$1" | grep -Eqi "$2"; then fail "unexpected '$2' in $1"; fi; }
reject_fixed() { if grep -Fq "$1" "$2"; then fail "unexpected '$1' in $2"; fi; }

QML_FILES="component/scourge-packages/tweaks/Tile.qml
component/scourge-packages/tweaks/TweaksText.qml
component/scourge-packages/tweaks/ControlRow.qml
component/scourge-packages/tweaks/QVerticalButton.qml
component/scourge-packages/tweaks/Q_StraightScrollBar_Opt.qml
component/scourge-packages/tweaks/controls/Toggle.qml
component/scourge-packages/tweaks/controls/Slider.qml
component/scourge-packages/tweaks/controls/Select.qml
component/scourge-packages/tweaks/controls/Timezone.qml
component/scourge-packages/tweaks/controls/Action.qml
HomeScreen/scourge-packages/tweaks/Page.qml"
for f in $QML_FILES; do
    [ -f "$Q/$f" ] || fail "missing $f"
done

# --- Qt 5.4 baseline: reject APIs introduced in later Qt releases -------------
for f in $QML_FILES; do
    reject_code "$Q/$f" 'Qt\.callLater'
    reject_code "$Q/$f" '\b(TapHandler|DragHandler|HoverHandler|PinchHandler|WheelHandler)\b'
    reject_code "$Q/$f" '\bTableView\b'
done

# --- page/tile contract -------------------------------------------------------
check 'signal activated()' "$TILE"
check 'property int qmlGeneration' "$TILE"
check 'property int qmlGeneration' "$PAGE"
check 'signal closeRequested()' "$PAGE"
check 'property var pageHost' "$PAGE"
check 'property var entry' "$PAGE"
check '/control/' "$PAGE"
check 'state_revision' "$PAGE"
check 'doc.descriptors' "$PAGE"
check 'id: icon' "$TILE"
check 'import "."' "$TILE"
check 'objectName: "tweaksTileLabel"' "$TILE"
check 'anchors.verticalCenter: icon.bottom' "$TILE"
check 'anchors.verticalCenterOffset: 38' "$TILE"
check 'text: TweaksText.tr("Tweaks")' "$TILE"
# The title uses the QText default HomeThemeHelper.normalTextColor, matching
# SCOURGE/Battery/Reboot; the blue identity is the icon asset, not the text.
reject_code "$TILE" 'color:'

# A qmldir singleton in the same directory is not visible unless that
# directory is imported. Every component-root file that uses TweaksText must
# import "."; Page.qml and controls/Timezone.qml use their own package import.
for f in "$Q/component/scourge-packages/tweaks/"*.qml; do
    if code "$f" | grep -q 'TweaksText\.'; then
        code "$f" | grep -q '^import "\."$' || \
            fail "$(basename "$f") references TweaksText without import \".\""
    fi
done

# --- WS1b bridge: loopback POST only; no credential in QML --------------------
check 'http://127.0.0.1:8091/v1/apply' "$PAGE"
check 'xhr.open("POST", bridgeUrl)' "$PAGE"
check 'setRequestHeader("Content-Type", "text/plain;charset=UTF-8")' "$PAGE"
check 'payload.host = "tweaks"' "$PAGE"
check 'payload.id = id' "$PAGE"
check 'payload.state_revision = registryRevision' "$PAGE"
check 'if (data.state_revision) stateRevision = data.state_revision' "$PAGE"
check 'if (data.state_revision) registryRevision = data.state_revision' "$PAGE"
check '{ value: value }' "$PAGE"
check '{ run: true }' "$PAGE"
check 'JSON.stringify(payload)' "$PAGE"
check 'if (xhr.status === 0)' "$PAGE"
check 'var allowFallback = intent.value !== undefined' "$PAGE"
check 'if (allowFallback)' "$PAGE"
check 'function bridgeGet(body, intent, title)' "$PAGE"
# The call site must be pinned separately from the function definition; a
# bare token check would still pass if the fallback call were deleted.
check '^[[:space:]]*bridgeGet(body, intent, title)$' "$PAGE"
check 'xhr.open("GET", bridgeUrl + "?payload="' "$PAGE"
check 'encodeURIComponent(body)' "$PAGE"
check 'property var bridgeXhr' "$PAGE"
check 'root.bridgeXhr = xhr' "$PAGE"
check 'if (root.bridgeXhr === xhr) root.bridgeXhr = null' "$PAGE"
reject_fixed '?run=' "$PAGE"
reject_fixed '?state_revision=' "$PAGE"
reject_fixed '?value=' "$PAGE"
reject_code "$PAGE" 'capability'

check 'options_file' "$PAGE"
check 'loadTimezoneOptions' "$PAGE"
check 'controls = \[\]' "$PAGE"
check 'data.state_revision' "$PAGE"
check 'registryRevision' "$PAGE"
reject 'stateRevision = flat.revision' "$PAGE"
check 'Refreshing control state' "$PAGE"
reject 'TWEAKS_PAYLOAD_260128' "$PAGE"

# --- M1 descriptor metadata, count, groups, flat stock skeleton ---------------
check 'property var groups' "$PAGE"
check 'groupRank' "$PAGE"
check 'groupOrder' "$PAGE"
check 'tweaksGroup-' "$PAGE"
check 'buildCountText' "$PAGE"
check '"settings"' "$PAGE"
check '"actions"' "$PAGE"
check 'ConstantModel.FONT_SIZE_48' "$PAGE"
check 'ConstantModel.FONT_SIZE_39' "$PAGE"
check 'ConstantModel.FONT_SIZE_33' "$PAGE"
check 'ConstantModel.FONT_SIZE_39' "$ROW"
check 'ConstantModel.FONT_SIZE_33' "$ROW"
check 'HomeThemeHelper.normalTextColor' "$PAGE"
check 'HomeThemeHelper.normalContentTextColor' "$ROW"
check 'HomeThemeHelper.disableTextColor' "$PAGE"
check 'co_bg_list_line' "$ROW"
check 'Q_ThemeImage' "$ROW"
check 'hasDescription' "$ROW"
check 'rowDescription' "$ROW"
check 'Unsupported: ' "$ROW"
check 'Q_StraightScrollBar_Opt' "$PAGE"
check 'QVerticalButton' "$PAGE"
check 'import "../../../component"' "$PAGE"
# Directory singleton import: TweaksText lives in this directory's qmldir.
check '^import "\."$' "$ROW"
check '^import "\."$' "$TILE"
check 'metaFor' "$PAGE"
check 'dynamicOptions' "$PAGE"
check 'property string meta' "$ROW"
check 'property var optionList' "$ROW"
check 'tweaksRowMeta' "$ROW"
check 'optionList' "$PAGE"
check 'root.row.optionList' "$SELECT"
for f in "$SELECT" "$TIMEZONE" "$ACTION" "$SLIDER"; do
    check 'import "../../.."' "$f"
done
check 'visible: list.contentHeight > list.height' "$PAGE"
check 'running: visible' "$PAGE"
check 'registryState = "loading"' "$PAGE"
check 'stateText' "$PAGE"
check 'Loading tweaks' "$PAGE"
check 'tweaksBanner' "$PAGE"
check 'bannerText' "$PAGE"
check 'bannerError' "$PAGE"
reject 'radius: 14' "$PAGE"
reject 'controls.slice()' "$PAGE"
reject 'MouseArea' "$ROW"
reject 'radius:' "$ROW"

# --- F7/M3 day/night surface and page-chrome localization ---------------------
check 'objectName: "tweaksBackground"' "$PAGE"
check 'GENERAL_COLOR_BRIGHT_GREY' "$PAGE"
check 'GENERAL_COLOR_BLACK_HMC' "$PAGE"
check 'dayLightSuffix' "$PAGE"
check 'function tr' "$PAGE"
check 'TweaksText.tr' "$PAGE"
check 'singleton TweaksText' "$QD"
check 'getDefineLocalize' "$TEXT"
check 'textUpdate' "$TEXT"
check 'tr("Close")' "$PAGE"
check 'tr("Retry")' "$PAGE"
check 'tr("Cancel")' "$PAGE"
check 'tr("OK")' "$PAGE"
check 'tr("Warning")' "$PAGE"
check 'tr("Back")' "$PAGE"
check 'TweaksText.tr' "$ROW"
check 'TweaksText.tr' "$TILE"
reject 'property var zones' "$ROW"
reject 'onZonesChanged' "$ROW"

# --- F1/F12 delegate contract (P0) -------------------------------------------
check 'property var control: null' "$TOGGLE"
check 'MouseArea' "$TOGGLE"
check 'tweaksToggleInput' "$TOGGLE"
check 'HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY' "$TOGGLE"
check 'QML_Handler.qmlSendEvtKey' "$TOGGLE"
check 'root.itemPressed()' "$TOGGLE"
check 'root.itemReleased()' "$TOGGLE"
check 'root.itemCanceled()' "$TOGGLE"

# The car QItem is a base only; the test stub must match it so a product
# control cannot lean on stub-provided input or sound.
check 'signal released_sdata(var data)' "$QITEM"
check 'function itemPressed()' "$QITEM"
reject_code "$QITEM" 'MouseArea'
reject_code "$QITEM" 'Timer'
reject_code "$QITEM" 'QML_Handler'

[ ! -f "$HERE/qt/support/common/QVerticalButton.qml" ] || \
    fail "the package-local QVerticalButton must be what the test exercises"
[ ! -f "$HERE/qt/support/common/Q_StraightScrollBar_Opt.qml" ] || \
    fail "the package-local scrollbar must be what the test exercises"
check 'if (item.value !== undefined && root.value !== undefined)' "$ROW"
check 'if (item.control !== undefined)' "$ROW"
value_line=$(grep -n 'if (item.value !== undefined' "$ROW" | head -1 | cut -d: -f1)
control_line=$(grep -n 'if (item.control !== undefined' "$ROW" | head -1 | cut -d: -f1)
[ -n "$value_line" ] && [ -n "$control_line" ] || fail "row delegate guards missing"
[ "$value_line" -lt "$control_line" ] || fail "row must assign value before control"

# --- M3 long-copy clamp and elision ------------------------------------------
check 'maximumLineCount' "$PAGE"
check 'confirmBodyLines' "$PAGE"
check 'elide: Text.ElideRight' "$PAGE"
check 'tweaksPickerOptionText-' "$PAGE"
check 'tweaksTimezoneValue' "$TIMEZONE"
check 'tweaksSelectValue' "$SELECT"

# --- M2 native interaction layer ---------------------------------------------
# Toggle: stock QItem base and check images; the control owns its input
# because the car QItem supplies none.
check '^QItem {' "$TOGGLE"
check 'usingBeepSound: true' "$TOGGLE"
check 'Accessible.role' "$TOGGLE"
check 'Accessible.checked' "$TOGGLE"
check 'co_btn_check_on_n' "$TOGGLE"
check 'co_btn_check_off_n' "$TOGGLE"
check 'row.commit(!root.value)' "$TOGGLE"
check 'MouseArea {' "$TOGGLE"
reject 'Rectangle' "$TOGGLE"

# Slider: QItem root, real rail/fill/thumb, snapped steps, seconds label.
check '^QItem {' "$SLIDER"
check 'function snapValue' "$SLIDER"
check 'function formatValue' "$SLIDER"
check 'toFixed(1)' "$SLIDER"
check 'tweaksSliderTrack' "$SLIDER"
check 'tweaksSliderMinus' "$SLIDER"
check 'tweaksSliderPlus' "$SLIDER"
check 'EVT_HOME_SOUND_BEEP_PLAY' "$SLIDER"
check 'onCanceled' "$SLIDER"
check 'Accessible.role' "$SLIDER"

# Select/timezone/action: stock 3-slice button, request the page overlay.
for f in "$SELECT" "$TIMEZONE" "$ACTION"; do
    check '^QHMI_ToggleButton {' "$f"
    check 'onBtnRelease' "$f"
    reject 'MouseArea' "$f"
done
check 'row.requestPicker()' "$SELECT"
check 'row.requestPicker()' "$TIMEZONE"
check 'row.requestAction()' "$ACTION"
check 'verbLabel' "$ACTION"

# Page picker: region then zone, selected state, Back and Cancel, stable value.
check 'openPicker' "$PAGE"
check 'pickerSelect' "$PAGE"
check 'pickerLevel === "region"' "$PAGE"
check 'pickerLevel === "zone"' "$PAGE"
check 'zones.length === 1' "$PAGE"
check 'tweaksPickerBack' "$PAGE"
check 'tweaksPickerCancel' "$PAGE"
check 'closePicker' "$PAGE"
check 'pickerIsSelected' "$PAGE"

# Confirm: descriptor confirm is the body, OK left / Cancel right, page state.
check 'openConfirm' "$PAGE"
check 'acceptConfirm' "$PAGE"
check 'confirmControl.confirm' "$PAGE"
check 'tweaksConfirmBody' "$PAGE"
check 'tweaksConfirmWarning' "$PAGE"
check 'tweaksConfirmOk' "$PAGE"
check 'tweaksConfirmCancel' "$PAGE"
check 'GENERAL_OPACITY_PERCENT_70' "$PAGE"
check 'APP_HOME_POPUP_BUTTON_HEIGHT' "$PAGE"

# Per-row busy/error plus the page retry banner.
check 'property var rowStates' "$PAGE"
check 'function setRowState' "$PAGE"
check 'function rowBusy' "$PAGE"
check 'function rowErrorFor' "$PAGE"
check 'property var pendingPrevious' "$PAGE"
check 'function failedApply' "$PAGE"
check 'tweaksRetry' "$PAGE"
check 'retryFailed' "$PAGE"
check 'property var failedIntents' "$PAGE"
check 'Object.prototype.hasOwnProperty.call' "$PAGE"
check 'function refreshStateRevision' "$PAGE"
check 'if (serviceUnavailable)' "$PAGE"
check 'locked: root.serviceUnavailable' "$PAGE"
check 'property bool locked' "$ROW"
check 'packages.join(" · ")' "$PAGE"
check 'property var busy' "$ROW"
check 'property string rowError' "$ROW"
check 'property string hint' "$ROW"
check 'delegateEnabled' "$ROW"

# Dependency gating is page-local and documented as a contract gap.
check 'property var dependencies' "$PAGE"
check 'auto-dst.enabled' "$PAGE"
check 'disclaimer.enabled' "$PAGE"
check 'Enable Automatic DST first' "$PAGE"
check 'Enable auto-accept first' "$PAGE"
check 'dependencyHint' "$PAGE"

# Diagnostics verb labels and warning copy, not color alone.
check 'function actionVerb' "$PAGE"
check '"Identify"' "$PAGE"
check '"Release"' "$PAGE"
check 'dangerNote' "$ROW"
check 'Warning — ' "$ROW"

# Tile day/night icon and accessibility.
check 'dayLightSuffix' "$TILE"
check 'tweaks_icon_d.png' "$TILE"
check 'tweaks_icon_n.png' "$TILE"
check 'Accessible.role' "$TILE"
check 'Accessible.name' "$TILE"

# No hardcoded palette anywhere in the product QML.
for f in "$PAGE" "$ROW" "$TILE" "$TEXT" "$TOGGLE" "$SLIDER" "$SELECT" \
         "$TIMEZONE" "$ACTION" "$QV" "$QSB"; do
    reject 'color: *"#' "$f"
done

# --- installed layout and payload pins ---------------------------------------
python3 - "$ROOT/manifest.json" "$Q" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

manifest_path = Path(sys.argv[1])
qml_root = Path(sys.argv[2])
package_root = manifest_path.parent
manifest = json.load(open(manifest_path, encoding="utf-8"))
payload = {entry["path"] for entry in manifest["payload"]}
files = {entry["payload"]: entry["destination"] for entry in manifest["files"]}
required = {
    "qml/component/Tile.qml": "scourge-packages/tweaks/Tile.qml",
    "qml/component/ControlRow.qml": "scourge-packages/tweaks/ControlRow.qml",
    "qml/component/TweaksText.qml": "scourge-packages/tweaks/TweaksText.qml",
    "qml/component/controls/Toggle.qml": "scourge-packages/tweaks/controls/Toggle.qml",
    "qml/component/controls/Slider.qml": "scourge-packages/tweaks/controls/Slider.qml",
    "qml/component/controls/Select.qml": "scourge-packages/tweaks/controls/Select.qml",
    "qml/component/controls/Timezone.qml": "scourge-packages/tweaks/controls/Timezone.qml",
    "qml/component/controls/Action.qml": "scourge-packages/tweaks/controls/Action.qml",
    "qml/component/QVerticalButton.qml": "scourge-packages/tweaks/QVerticalButton.qml",
    "qml/component/Q_StraightScrollBar_Opt.qml": "scourge-packages/tweaks/Q_StraightScrollBar_Opt.qml",
    "qml/HomeScreen/Page.qml": "scourge-packages/tweaks/Page.qml",
}
for path, suffix in required.items():
    assert path in payload, f"{path} missing from manifest payload"
    assert path in files, f"{path} missing from manifest files"
    assert files[path].endswith(suffix), (path, files[path])


def expected_manifest_path(relative: Path):
    parts = relative.parts
    if parts[0] == "component" and len(parts) > 3:
        return "qml/component/" + "/".join(parts[3:])
    if parts[0] == "HomeScreen" and len(parts) > 3:
        return "qml/HomeScreen/" + "/".join(parts[3:])
    return None


expected_qml = {expected_manifest_path(p.relative_to(qml_root))
                for p in qml_root.rglob("*.qml")}
expected_qml.discard(None)
installed_qml = {path for path in payload if path.endswith(".qml")}
assert expected_qml == installed_qml, (
    "installed QML differs from the artifact tree",
    sorted(expected_qml - installed_qml), sorted(installed_qml - expected_qml))


def source_for(path: str) -> Path:
    if path.startswith("qml/component/assets/"):
        return package_root / "artifacts/assets/tweaks" / Path(path).name
    if path.startswith("qml/component/"):
        return qml_root / "component/scourge-packages/tweaks" / path[len("qml/component/"):]
    if path.startswith("qml/HomeScreen/"):
        return qml_root / "HomeScreen/scourge-packages/tweaks" / path[len("qml/HomeScreen/"):]
    return package_root / path


for entry in manifest["payload"]:
    source = source_for(entry["path"])
    assert source.is_file(), f"missing source for {entry['path']}: {source}"
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    assert digest == entry["sha256"], (
        f"{entry['path']}: manifest sha256 is stale; run "
        "packages/common/test_tweaks_platform_plan.py --write-manifests")
    assert source.stat().st_size == entry["size"], (
        f"{entry['path']}: manifest size is stale")
payload_paths = {entry["path"] for entry in manifest["payload"]}
assert payload_paths == {entry["payload"] for entry in manifest["files"]}, (
    "manifest payload and files entries disagree")

for entry in manifest["files"]:
    source = source_for(entry["payload"])
    assert source.is_file(), (
        f"missing source for files entry {entry['payload']}: {source}")
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    assert digest == entry["sha256"], (
        f"{entry['payload']}: files sha256 is stale; run "
        "packages/common/test_tweaks_platform_plan.py --write-manifests")
    assert source.stat().st_size == entry["size"], (
        f"{entry['payload']}: files size is stale")
print("PASS: tweaks manifest pins both payload and files entries")
PY

# --- Qt gate wiring -----------------------------------------------------------
[ -f "$QT/test_page.sh" ] || fail "missing tests/qt/test_page.sh"
[ -f "$QT/tst_page.qml" ] || fail "missing tests/qt/tst_page.qml"
check 'QWARN' "$QT/test_page.sh"
check 'qmltestrunner' "$QT/test_page.sh"
check '1280 1920' "$QT/test_page.sh"
check 'test_slider_steps_seconds_and_click' "$QT/tst_page.qml"
check 'test_slider_real_drag_and_beep' "$QT/tst_page.qml"
check 'test_timezone_picker_region_then_zone' "$QT/tst_page.qml"
check 'test_action_confirm_body_and_ok' "$QT/tst_page.qml"
check 'test_dependency_gating' "$QT/tst_page.qml"
check 'test_row_error_and_retry' "$QT/tst_page.qml"
check 'confirm-danger.png' "$QT/tst_page.qml"
check 'row-error.png' "$QT/tst_page.qml"
check 'test_page_background_day_night' "$QT/tst_page.qml"
check 'test_localized_chrome_reevaluates' "$QT/tst_page.qml"
check 'test_confirm_long_copy_clamps' "$QT/tst_page.qml"
check 'test_long_timezone_elides' "$QT/tst_page.qml"
check 'test_unknown_kind_fallback' "$QT/tst_page.qml"
check 'test_touch_targets_and_scrollbar' "$QT/tst_page.qml"
check 'page-night.png' "$QT/tst_page.qml"
check 'localized.png' "$QT/tst_page.qml"
check 'confirm-long.png' "$QT/tst_page.qml"
check 'timezone-long.png' "$QT/tst_page.qml"
check 'unknown.png' "$QT/tst_page.qml"
check 'test_two_row_retry_replays_each_failure' "$QT/tst_page.qml"
check 'test_delayed_read_rollback_restores_default' "$QT/tst_page.qml"
check 'test_service_lock_blocks_writes' "$QT/tst_page.qml"
check 'test_scrollbar_hidden_without_overflow' "$QT/tst_page.qml"
check 'test_picker_scrolls_selected_zone' "$QT/tst_page.qml"
check 'test_disclaimer_dependency_pair' "$QT/tst_page.qml"
check 'test_timer_stops_when_hidden' "$QT/tst_page.qml"
check 'test_multipackage_group_keeps_ids' "$QT/tst_page.qml"
check 'picker-scroll.png' "$QT/tst_page.qml"
check 'test_dlt_dynamic_options_and_metadata' "$QT/tst_page.qml"
check 'dlt-context.png' "$QT/tst_page.qml"
check 'drag.png' "$QT/tst_page.qml"
check 'service-locked.png' "$QT/tst_page.qml"

python3 "$HERE/test_descriptors.py"
echo "PASS: TS3 host QML/delegates/control-client checks"
