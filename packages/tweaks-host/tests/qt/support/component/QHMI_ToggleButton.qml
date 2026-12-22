// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock 3-slice QHMI_ToggleButton (78 px popup
// button row). The product component swaps stock press images and beeps on
// release; the stub keeps the label API and the release signal.
import QtQuick 2.0
import "common"

Item {
    id: root
    property string label: ""
    property int labelSize: 39
    property color labelColor: "#62797f"
    property bool usingBeepSound: false
    signal btnPressed()
    signal btnRelease()
    signal btnCancel()

    Rectangle {
        anchors.fill: parent
        color: area.pressed ? "#2f4b57" : "#1b2a33"
        border.color: "#3d5560"
    }

    QText {
        anchors.centerIn: parent
        text: root.label
        font.pixelSize: root.labelSize
        color: root.labelColor
    }

    MouseArea {
        id: area
        anchors.fill: parent
        onPressed: root.btnPressed()
        onClicked: root.btnRelease()
    }
}
