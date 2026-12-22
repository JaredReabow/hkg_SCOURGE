// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Timezone control. Tapping opens the page picker (region, then zone); the
// value changes only when a zone is chosen. The button is the stock 3-slice
// QHMI_ToggleButton. The value is a first-party elided QText over the button
// so a long IANA name cannot run under the caret.
import QtQuick 2.0
import ".."
import "../../.."
import "../../../common"

QHMI_ToggleButton {
    id: root
    width: 340
    height: 56
    property var row: null
    property var control: null
    property string value: ""

    label: ""
    enabled: !(row && row.busy)

    QText {
        objectName: "tweaksTimezoneValue"
        x: 16
        width: parent.width - 60
        height: parent.height
        text: root.value.length ? root.value
                                : TweaksText.tr("Choose timezone")
        font.pixelSize: ConstantModel.FONT_SIZE_27
        color: HomeThemeHelper.normalTextColor
        elide: Text.ElideRight
        verticalAlignment: Text.AlignVCenter
    }

    QText {
        anchors.right: parent.right
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        text: "▾"
        font.pixelSize: ConstantModel.FONT_SIZE_24
        color: HomeThemeHelper.normalTextColor
    }

    onBtnRelease: if (root.row) root.row.requestPicker()
}
