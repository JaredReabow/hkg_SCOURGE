// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0

Item {
    id: root
    width: 108
    height: 52
    property var row: null
    property bool value: false

    Rectangle {
        anchors.fill: parent
        radius: 26
        color: root.value ? "#2E7D32" : "#3A3A3A"
        border.color: root.value ? "#4CAF50" : "#555555"
        border.width: 1
    }

    Rectangle {
        width: 40; height: 40; radius: 20
        y: 6
        x: root.value ? parent.width - 46 : 6
        color: "#FFFFFF"
        Behavior on x { NumberAnimation { duration: 120 } }
    }

    MouseArea {
        anchors.fill: parent
        onClicked: if (root.row) root.row.valueEdited(!root.value)
    }
}
