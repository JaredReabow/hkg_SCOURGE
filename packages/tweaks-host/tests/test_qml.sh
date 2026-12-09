#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TS3 static host contract checks; Qt runtime/vendor 5.4 validation is later.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
Q="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0"
for f in \
    component/scourge-packages/tweaks/Tile.qml \
    component/scourge-packages/tweaks/ControlRow.qml \
    component/scourge-packages/tweaks/controls/Toggle.qml \
    component/scourge-packages/tweaks/controls/Slider.qml \
    component/scourge-packages/tweaks/controls/Select.qml \
    component/scourge-packages/tweaks/controls/Timezone.qml \
    component/scourge-packages/tweaks/controls/Action.qml \
    HomeScreen/scourge-packages/tweaks/Page.qml; do
    [ -f "$Q/$f" ] || { echo "missing $f" >&2; exit 1; }
done
grep -q 'signal activated()' "$Q/component/scourge-packages/tweaks/Tile.qml"
grep -q 'property int qmlGeneration' "$Q/component/scourge-packages/tweaks/Tile.qml"
grep -q 'property int qmlGeneration' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'signal closeRequested()' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'property var pageHost' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q '/control/' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
PAGE="$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'state_revision' "$PAGE"
grep -q 'doc.descriptors' "$PAGE"
# WS1b: apply goes to the loopback bridge with a JSON body. The capability is
# minted by the manager on its Unix socket and never reaches QML, so no
# credential and no counter travels in a query string.
grep -q 'http://127.0.0.1:8091/v1/apply' "$PAGE"
grep -q 'xhr.open("POST", bridgeUrl)' "$PAGE"
grep -q 'setRequestHeader("Content-Type", "application/json")' "$PAGE"
grep -q 'payload.host = "tweaks"' "$PAGE"
grep -q 'payload.id = id' "$PAGE"
grep -q 'payload.state_revision = stateRevision' "$PAGE"
grep -q '{ value: value }' "$PAGE"
grep -q '{ run: true }' "$PAGE"
grep -q 'JSON.stringify(payload)' "$PAGE"
! grep -q '?run=' "$PAGE"
! grep -q '?state_revision=' "$PAGE"
! grep -q '?value=' "$PAGE"
! grep -qi 'capability' "$PAGE"
grep -q 'control.zones' "$Q/component/scourge-packages/tweaks/controls/Timezone.qml"
grep -q 'control.confirm' "$Q/component/scourge-packages/tweaks/controls/Action.qml"
grep -q 'options_file' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'options_sha256' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'loadTimezoneOptions' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'doc.descriptors' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'controls = \[\]' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'd.state_revision' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'registryRevision' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
! grep -q 'stateRevision = flat.revision' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
grep -q 'Refreshing control state' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
[ "$(grep -c 'MouseArea' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml")" -eq 1 ]
! grep -q 'TWEAKS_PAYLOAD_260128' "$Q/HomeScreen/scourge-packages/tweaks/Page.qml"
echo "PASS: TS3 host QML/delegates/control-client checks"
