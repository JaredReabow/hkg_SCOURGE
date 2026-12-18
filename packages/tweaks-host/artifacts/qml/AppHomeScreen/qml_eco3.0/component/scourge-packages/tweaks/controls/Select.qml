// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Stable-option control. Tapping opens the page picker; nothing is written
// until an option is confirmed there. The button is the stock 3-slice
// QHMI_ToggleButton; the selected label is an elided first-party QText so a
// long option label cannot run under the caret.
import QtQuick 2.0
import "../../.."
import "../../../common"

QHMI_ToggleButton {
    id: root
    width: 300
    height: 56
    property var row: null
    property var control: null
    property string value: ""

    label: ""
    enabled: !(row && row.busy)

    function options() {
        // The page resolves dynamic runtime options (e.g. DLT contexts) and
        // passes them through its row delegate; static descriptor options are
        // the fallback (including standalone delegate tests).
        if (root.row && root.row.optionList !== null
                && root.row.optionList !== undefined)
            return root.row.optionList
        return root.control && root.control.options ? root.control.options : []
    }

    function labelFor(id) {
        var entries = options()
        for (var i = 0; i < entries.length; i++) {
            var optionId = typeof entries[i] === "string"
                           ? entries[i] : entries[i].id
            if (optionId === id)
                return typeof entries[i] === "string"
                       ? entries[i] : (entries[i].label || entries[i].id)
        }
        return id
    }

    QText {
        objectName: "tweaksSelectValue"
        x: 16
        width: parent.width - 60
        height: parent.height
        text: root.labelFor(root.value)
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
