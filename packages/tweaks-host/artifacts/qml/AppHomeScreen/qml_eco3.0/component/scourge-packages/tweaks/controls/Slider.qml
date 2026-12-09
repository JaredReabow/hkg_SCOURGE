// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../../common"

Item {
    id: root
    width: 300
    height: 60
    property var row: null
    property var control: null
    property int value: 0

    function step(dir) {
        var step = root.control && root.control.step ? root.control.step : 1
        var min = root.control && root.control.min !== undefined ? root.control.min : 0
        var max = root.control && root.control.max !== undefined ? root.control.max : 100
        var next = Math.max(min, Math.min(max, root.value + dir * step))
        if (root.row) root.row.valueEdited(next)
    }

    Rectangle {
        x: 0; y: 6
        width: 58; height: 48; radius: 8
        color: minus.pressed ? "#444444" : "#2A2A2A"
        QText { anchors.centerIn: parent; text: "−"; font.pixelSize: 28; color: "#FFFFFF" }
        MouseArea { id: minus; anchors.fill: parent; onClicked: root.step(-1) }
    }

    Rectangle {
        x: parent.width - 58; y: 6
        width: 58; height: 48; radius: 8
        color: plus.pressed ? "#444444" : "#2A2A2A"
        QText { anchors.centerIn: parent; text: "+"; font.pixelSize: 28; color: "#FFFFFF" }
        MouseArea { id: plus; anchors.fill: parent; onClicked: root.step(1) }
    }

    QText {
        anchors.centerIn: parent
        text: root.value + (root.control && root.control.unit ? root.control.unit : "")
        font.pixelSize: 22
        color: "#FFFFFF"
    }
}
