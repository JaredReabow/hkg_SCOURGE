// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../../common"

Item {
    id: root
    width: 220
    height: 52
    property var row: null
    property var control: null
    property bool confirmOpen: false

    Rectangle {
        anchors.fill: parent
        radius: 8
        color: area.pressed ? "#8A1C1C" : (root.control && root.control.danger ? "#5A1A1A" : "#2A2A2A")
        border.color: "#555555"
        QText {
            anchors.centerIn: parent
            text: root.confirmOpen ? (root.control && root.control.confirm ? root.control.confirm : "Confirm") : "Run"
            font.pixelSize: 22
            color: "#FFFFFF"
        }
        MouseArea {
            id: area
            anchors.fill: parent
            onClicked: {
                if (root.confirmOpen) {
                    root.confirmOpen = false
                    if (root.row) root.row.actionRun()
                } else {
                    root.confirmOpen = true
                }
            }
        }
    }
}
