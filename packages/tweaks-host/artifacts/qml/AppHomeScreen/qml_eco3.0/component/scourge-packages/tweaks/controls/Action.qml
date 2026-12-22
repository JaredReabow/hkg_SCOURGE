// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// No-value action control. The button carries a short verb; the descriptor
// `confirm` text is the popup body, never the button label. Stock 3-slice
// QHMI_ToggleButton, so press/beep/slide-off are the native ones.
import QtQuick 2.0
import "../../.."
import "../../../common"

QHMI_ToggleButton {
    id: root
    width: 220
    height: 56
    property var row: null
    property var control: null
    property string verbLabel: ""

    label: root.verbLabel.length ? root.verbLabel
                                 : (root.control ? root.control.title : "")
    labelSize: ConstantModel.FONT_SIZE_27
    labelColor: HomeThemeHelper.normalTextColor
    enabled: !(row && row.busy)

    onBtnRelease: if (root.row) root.row.requestAction()
}
