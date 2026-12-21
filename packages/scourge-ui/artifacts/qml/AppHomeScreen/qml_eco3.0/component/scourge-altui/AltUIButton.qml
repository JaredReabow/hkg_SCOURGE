// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"

// Experimental AltUI touch button: theme-role colours, 54 px touch height,
// and release-only activation. Callers own any beep/action semantics.
Item {
    id: root
    property string label: ""
    property bool emphasized: false
    signal clicked()

    width: 240
    height: 54
    opacity: root.enabled ? 1.0 : 0.45

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: "transparent"
        border.width: root.emphasized ? 3 : 2
        border.color: mouseArea.pressed && root.enabled
                      ? HomeThemeHelper.pressTextColor
                      : HomeThemeHelper.normalTextColor
    }

    QText {
        anchors.fill: parent
        anchors.leftMargin: 18
        anchors.rightMargin: 18
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        text: root.label
        textBold: root.emphasized
        color: mouseArea.pressed && root.enabled
               ? HomeThemeHelper.pressTextColor
               : HomeThemeHelper.normalTextColor
        font.pixelSize: ConstantModel.FONT_SIZE_33
        lineHeightMode: Text.FixedHeight
        lineHeight: 33
        wrapMode: Text.NoWrap
        elide: Text.ElideRight
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        enabled: root.enabled
        property bool atPressState: false
        onPressed: atPressState = true
        onPositionChanged: if (!containsMouse) atPressState = false
        onReleased: {
            if (root.enabled && containsMouse && atPressState)
                root.clicked()
            atPressState = false
        }
        onCanceled: atPressState = false
    }
}
